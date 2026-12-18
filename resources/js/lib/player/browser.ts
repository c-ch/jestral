import type { PlayerHost, StorageSlot } from "./player.svelte";

const STORAGE_KEYS: Record<StorageSlot, string> = {
  queue: "player.queue",
  position: "player.position",
};

function readStorage(slot: StorageSlot): string | null {
  try {
    return localStorage.getItem(STORAGE_KEYS[slot]);
  } catch {
    return null;
  }
}

export const browserHost: PlayerHost = (emit, controls) => {
  const audio = new Audio();
  let playGeneration = 0;

  audio.addEventListener("play", () => emit({ type: "playing" }));
  audio.addEventListener("pause", () => emit({ type: "paused" }));
  audio.addEventListener("ended", () => emit({ type: "ended" }));
  audio.addEventListener("error", () => emit({ type: "error" }));
  audio.addEventListener("timeupdate", () => emit({ type: "time", seconds: audio.currentTime }));
  audio.addEventListener("durationchange", () =>
    emit({ type: "duration", seconds: audio.duration }),
  );
  audio.addEventListener("loadedmetadata", () =>
    emit({ type: "loaded", duration: audio.duration }),
  );

  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") emit({ type: "hidden" });
  });
  window.addEventListener("pagehide", () => emit({ type: "unload" }));

  const { mediaSession } = navigator;
  mediaSession.setActionHandler("play", () => controls.play());
  mediaSession.setActionHandler("pause", () => controls.pause());
  mediaSession.setActionHandler("nexttrack", () => controls.next());
  mediaSession.setActionHandler("previoustrack", () => controls.previous());
  mediaSession.setActionHandler("seekto", ({ seekTime }) => {
    if (seekTime !== undefined) controls.seek(seekTime);
  });

  return {
    stored: {
      queue: readStorage("queue"),
      position: readStorage("position"),
    },
    dispatch(command) {
      switch (command.type) {
        case "play": {
          const generation = ++playGeneration;
          if (command.stream) {
            audio.src = command.stream.url;
            audio.currentTime = command.stream.at;
          }
          audio.play().catch((error: unknown) => {
            // Other rejections come from switching recordings or from errors the error event handles.
            if (
              generation === playGeneration &&
              error instanceof DOMException &&
              error.name === "NotAllowedError"
            ) {
              emit({ type: "paused" });
            }
          });
          break;
        }
        case "pause":
          audio.pause();
          break;
        case "seek":
          audio.currentTime = command.seconds;
          break;
        case "unload":
          playGeneration++;
          audio.pause();
          audio.removeAttribute("src");
          audio.load();
          break;
        case "mediaDisplay":
          mediaSession.metadata = new MediaMetadata({
            title: command.display.title,
            artist: command.display.artist,
            album: command.display.release,
            artwork: command.display.coverUrl ? [{ src: command.display.coverUrl }] : [],
          });
          break;
        case "mediaPosition":
          mediaSession.setPositionState({
            duration: command.duration,
            position: command.position,
            playbackRate: audio.playbackRate,
          });
          break;
        case "store":
          localStorage.setItem(STORAGE_KEYS[command.slot], command.value);
          break;
        case "listen": {
          const { recordingId, startedAt, playedSeconds } = command.listen;
          const body = JSON.stringify({
            recording_id: recordingId,
            started_at: startedAt.toISOString(),
            played_seconds: playedSeconds,
          });
          navigator.sendBeacon("/listens", new Blob([body], { type: "application/json" }));
          break;
        }
      }
    },
  };
};
