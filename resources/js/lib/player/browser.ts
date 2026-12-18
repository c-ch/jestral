import type {
  Listen,
  MediaDisplay,
  PlayerHost,
  PlayerHostCallbacks,
  StorageSlot,
} from "./player.svelte";

const STORAGE_KEYS: Record<StorageSlot, string> = {
  queue: "player.queue",
  position: "player.position",
};

const MEDIA_ACTIONS: Array<MediaSessionAction> = [
  "play",
  "pause",
  "nexttrack",
  "previoustrack",
  "seekto",
];

export function createBrowserHost(): PlayerHost {
  const audio = new Audio();
  let callbacks: PlayerHostCallbacks | undefined;
  let fallbackDuration = 0;
  let playGeneration = 0;

  const finiteDuration = () => (Number.isFinite(audio.duration) ? audio.duration : undefined);

  const updatePositionState = () => {
    const duration = finiteDuration() || fallbackDuration;
    if (!duration) return;
    navigator.mediaSession.setPositionState({
      duration,
      position: Math.min(audio.currentTime, duration),
      playbackRate: audio.playbackRate,
    });
  };

  return {
    connect(cb) {
      callbacks = cb;
      const controller = new AbortController();
      const { signal } = controller;

      audio.addEventListener(
        "play",
        () => {
          if (!audio.hasAttribute("src")) return;
          cb.audio.playing();
          updatePositionState();
        },
        { signal },
      );
      audio.addEventListener(
        "pause",
        () => {
          if (!audio.hasAttribute("src")) return;
          cb.audio.paused();
          updatePositionState();
        },
        { signal },
      );
      audio.addEventListener(
        "ended",
        () => {
          if (!audio.hasAttribute("src")) return;
          cb.audio.ended();
        },
        { signal },
      );
      audio.addEventListener(
        "error",
        () => {
          if (!audio.hasAttribute("src")) return;
          cb.audio.error();
        },
        { signal },
      );
      audio.addEventListener(
        "timeupdate",
        () => {
          if (!audio.hasAttribute("src") || audio.paused) return;
          cb.audio.time(audio.currentTime);
        },
        { signal },
      );
      audio.addEventListener("seeked", updatePositionState, { signal });
      audio.addEventListener(
        "durationchange",
        () => {
          if (!audio.hasAttribute("src")) return;
          cb.audio.duration(finiteDuration() ?? 0);
        },
        { signal },
      );
      audio.addEventListener(
        "loadedmetadata",
        () => {
          if (!audio.hasAttribute("src")) return;
          cb.audio.loaded(finiteDuration());
          updatePositionState();
        },
        { signal },
      );

      document.addEventListener(
        "visibilitychange",
        () => {
          if (document.visibilityState === "hidden") cb.page.hidden();
        },
        { signal },
      );
      window.addEventListener("pagehide", () => cb.page.unload(), { signal });

      const { mediaSession } = navigator;
      mediaSession.setActionHandler("play", () => cb.remote.play());
      mediaSession.setActionHandler("pause", () => cb.remote.pause());
      mediaSession.setActionHandler("nexttrack", () => cb.remote.next());
      mediaSession.setActionHandler("previoustrack", () => cb.remote.previous());
      mediaSession.setActionHandler("seekto", ({ seekTime }) => {
        if (seekTime !== undefined) cb.remote.seek(seekTime);
      });

      return () => {
        controller.abort();
        for (const action of MEDIA_ACTIONS) mediaSession.setActionHandler(action, null);
        callbacks = undefined;
      };
    },

    play(stream) {
      const generation = ++playGeneration;
      if (stream) {
        audio.src = stream.url;
        audio.currentTime = stream.at;
      }
      audio.play().catch((error: unknown) => {
        // Other rejections come from switching recordings or from errors the error event handles.
        if (
          generation === playGeneration &&
          error instanceof DOMException &&
          error.name === "NotAllowedError"
        ) {
          callbacks?.audio.autoplayBlocked();
        }
      });
    },

    pause() {
      audio.pause();
    },

    seek(seconds) {
      audio.currentTime = seconds;
    },

    unload() {
      playGeneration++;
      if (!audio.hasAttribute("src")) return;
      audio.pause();
      audio.removeAttribute("src");
      audio.load();
    },

    setMediaDisplay(display: MediaDisplay | null) {
      if (!display) {
        fallbackDuration = 0;
        navigator.mediaSession.metadata = null;
        return;
      }
      fallbackDuration = display.duration ?? 0;
      navigator.mediaSession.metadata = new MediaMetadata({
        title: display.title,
        artist: display.artist,
        album: display.release,
        artwork: display.coverUrl ? [{ src: display.coverUrl }] : [],
      });
    },

    readStorage(slot) {
      return localStorage.getItem(STORAGE_KEYS[slot]);
    },

    writeStorage(slot, value) {
      localStorage.setItem(STORAGE_KEYS[slot], value);
    },

    clearStorage() {
      localStorage.removeItem(STORAGE_KEYS.queue);
      localStorage.removeItem(STORAGE_KEYS.position);
    },

    sendListen({ recordingId, startedAt, playedSeconds }: Listen) {
      const body = JSON.stringify({
        recording_id: recordingId,
        started_at: startedAt.toISOString(),
        played_seconds: Math.floor(playedSeconds),
      });
      navigator.sendBeacon("/listens", new Blob([body], { type: "application/json" }));
    },
  };
}
