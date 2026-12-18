import { z } from "zod";

import {
  creditName,
  creditOf,
  recordingStreamUrl,
  releaseCoverUrl,
  recordingTitle,
  releaseTitle,
  type Recording,
  type Release,
} from "@/lib/library";

export type QueuedRecording = { recording: Recording; release: Release };

export type QueueEntry = QueuedRecording & { key: number; position: number };

export type Listen = {
  readonly recordingId: string;
  readonly startedAt: Date;
  readonly playedSeconds: number;
};

export type MediaDisplay = {
  readonly title: string;
  readonly artist: string;
  readonly release: string;
  readonly coverUrl: string | null;
  readonly duration: number | null;
};

export type StorageSlot = "queue" | "position";

export type PlayerHostCallbacks = {
  audio: {
    playing(): void;
    paused(): void;
    time(seconds: number): void;
    loaded(duration?: number): void;
    duration(seconds: number): void;
    ended(): void;
    error(): void;
    autoplayBlocked(): void;
  };
  page: {
    hidden(): void;
    unload(): void;
  };
  remote: {
    play(): void;
    pause(): void;
    next(): void;
    previous(): void;
    seek(seconds: number): void;
  };
};

export type PlayerHost = {
  connect(callbacks: PlayerHostCallbacks): () => void;
  play(stream?: { readonly url: string; readonly at: number }): void;
  pause(): void;
  seek(seconds: number): void;
  unload(): void;
  setMediaDisplay(display: MediaDisplay | null): void;
  readStorage(slot: StorageSlot): string | null;
  writeStorage(slot: StorageSlot, value: string): void;
  clearStorage(): void;
  sendListen(listen: Listen): void;
  now?(): Date;
  random?(): number;
};

type Queue = {
  entries: Array<QueueEntry>;
  index: number;
  shuffle: boolean;
  repeat: boolean;
};

const RESTART_THRESHOLD_SECONDS = 3;

const emptyQueue: Queue = {
  entries: [],
  index: 0,
  shuffle: false,
  repeat: false,
};

const creditSchema = z.looseObject({ role: z.string(), name: z.string() });

// Loose so that unchecked fields of a stored recording or release survive parsing.
const queueEntrySchema = z.looseObject({
  key: z.int(),
  position: z.int(),
  recording: z
    .looseObject({
      id: z.string(),
      title: z.string().nullable(),
      duration_ms: z.number().nullable(),
      credits: z.array(creditSchema),
    })
    .pipe(z.custom<Recording>()),
  release: z
    .looseObject({
      id: z.string(),
      title: z.string().nullable(),
      cover_version: z.number().nullable(),
    })
    .pipe(z.custom<Release>()),
});

// Browser storage can hold anything, so a stored play queue is checked before use.
const queueSchema: z.ZodType<Queue> = z
  .object({
    entries: z.array(queueEntrySchema),
    index: z.int().nonnegative(),
    shuffle: z.boolean(),
    repeat: z.boolean(),
  })
  .refine(({ entries, index }) => {
    const positions = new Set(entries.map((entry) => entry.position));
    return (
      index < entries.length &&
      new Set(entries.map((entry) => entry.key)).size === entries.length &&
      positions.size === entries.length &&
      [...positions].every((position) => position >= 0 && position < entries.length)
    );
  });

const positionSchema = z.number().nonnegative();

function shuffled<T>(items: Array<T>, random: () => number): Array<T> {
  const result = [...items];
  for (let i = result.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [result[i], result[j]] = [result[j], result[i]];
  }
  return result;
}

function currentEntry(queue: Queue): QueueEntry | undefined {
  return queue.entries[queue.index];
}

function upNextEntries(queue: Queue): Array<QueueEntry> {
  return queue.entries.slice(queue.index + 1);
}

function beginQueue(
  queue: Queue,
  recordings: Array<QueuedRecording>,
  start: number,
  random: () => number,
): Queue {
  const entries = recordings.map((recording, i) => ({ ...recording, key: i, position: i }));
  return queue.shuffle
    ? {
        ...queue,
        entries: [
          entries[start],
          ...shuffled(
            entries.filter((_, i) => i !== start),
            random,
          ),
        ],
        index: 0,
      }
    : { ...queue, entries, index: start };
}

function stepQueue(queue: Queue, delta: 1 | -1): { queue: Queue; wrapped: boolean } | undefined {
  const index = queue.index + delta;
  if (index < 0) return undefined;
  if (index >= queue.entries.length) {
    return { queue: { ...queue, index: 0 }, wrapped: true };
  }
  return { queue: { ...queue, index }, wrapped: false };
}

function insertIntoQueue(
  queue: Queue,
  at: number,
  position: number,
  recordings: Array<QueuedRecording>,
): Queue {
  const key = queue.entries.reduce((max, entry) => Math.max(max, entry.key), -1) + 1;
  const shifted = queue.entries.map((entry) =>
    entry.position >= position ? { ...entry, position: entry.position + recordings.length } : entry,
  );
  const added = recordings.map((recording, i) => ({
    ...recording,
    key: key + i,
    position: position + i,
  }));
  return { ...queue, entries: [...shifted.slice(0, at), ...added, ...shifted.slice(at)] };
}

function insertNext(queue: Queue, recordings: Array<QueuedRecording>): Queue {
  const position = (currentEntry(queue)?.position ?? -1) + 1;
  return insertIntoQueue(queue, queue.index + 1, position, recordings);
}

function insertLast(queue: Queue, recordings: Array<QueuedRecording>): Queue {
  return insertIntoQueue(queue, queue.entries.length, queue.entries.length, recordings);
}

function removeFromQueue(queue: Queue, key: number): Queue {
  const at = queue.entries.findIndex((entry) => entry.key === key);
  if (at === -1 || at === queue.index) return queue;
  const { position } = queue.entries[at];
  const entries = queue.entries
    .filter((_, i) => i !== at)
    .map((entry) =>
      entry.position > position ? { ...entry, position: entry.position - 1 } : entry,
    );
  return { ...queue, entries, index: at < queue.index ? queue.index - 1 : queue.index };
}

function toggleQueueShuffle(queue: Queue, random: () => number): Queue {
  const { entries, index } = queue;
  if (queue.shuffle) {
    const key = currentEntry(queue)?.key;
    const sorted = [...entries].sort((a, b) => a.position - b.position);
    const restored = sorted.findIndex((entry) => entry.key === key);
    return { ...queue, shuffle: false, entries: sorted, index: Math.max(restored, 0) };
  }
  const rest = shuffled(entries.slice(index + 1), random);
  return { ...queue, shuffle: true, entries: [...entries.slice(0, index + 1), ...rest] };
}

function toggleQueueRepeat(queue: Queue): Queue {
  return { ...queue, repeat: !queue.repeat };
}

export class Player {
  #host: PlayerHost;
  #teardown: () => void;
  #disposed = false;
  #loaded = false;

  #queue = $state.raw<Queue>(emptyQueue);
  #paused = $state(true);
  #currentTime = $state(0);
  #mediaDuration = $state(0);

  #listen: Listen | undefined;
  #listenPosition: number | undefined;

  #skipDirection: 1 | -1 = 1;
  #failedFrom: number | undefined;
  #failedCount = 0;

  readonly current: QueueEntry | undefined = $derived(currentEntry(this.#queue));

  readonly upNext: Array<QueueEntry> = $derived(upNextEntries(this.#queue));

  readonly duration = $derived.by(() => {
    const ms = this.current?.recording.duration_ms;
    return ms == null ? this.#mediaDuration : ms / 1000;
  });

  get shuffle() {
    return this.#queue.shuffle;
  }

  get repeat() {
    return this.#queue.repeat;
  }

  get paused() {
    return this.#paused;
  }

  get currentTime() {
    return this.#currentTime;
  }

  constructor(host: PlayerHost) {
    this.#host = host;
    this.#teardown = host.connect(this.#callbacks());

    const queue = this.#readStorage("queue", queueSchema);
    if (queue) {
      const position = this.#readStorage("position", positionSchema) ?? 0;
      this.#load(queue, false, position);
    }
  }

  playRecordings(recordings: Array<QueuedRecording>, start: number) {
    if (this.#disposed || start < 0 || start >= recordings.length) return;
    this.#skipDirection = 1;
    this.#resetSkip();
    this.#load(beginQueue(this.#queue, recordings, start, this.#random), true);
  }

  playNext(recordings: Array<QueuedRecording>) {
    if (this.#disposed || recordings.length === 0) return;
    if (!this.current) return this.playRecordings(recordings, 0);
    this.#queue = insertNext(this.#queue, recordings);
    this.#saveQueue();
  }

  playLast(recordings: Array<QueuedRecording>) {
    if (this.#disposed || recordings.length === 0) return;
    if (!this.current) return this.playRecordings(recordings, 0);
    this.#queue = insertLast(this.#queue, recordings);
    this.#saveQueue();
  }

  remove(key: number) {
    if (this.#disposed) return;
    this.#queue = removeFromQueue(this.#queue, key);
    this.#saveQueue();
  }

  play() {
    if (this.#disposed || !this.current) return;
    if (!this.#loaded) {
      this.#resetSkip();
      return this.#load(this.#queue, true, this.#currentTime);
    }
    this.#paused = false;
    this.#host.play();
  }

  pause() {
    if (this.#disposed) return;
    this.#paused = true;
    if (this.#loaded) this.#host.pause();
  }

  togglePlay() {
    if (this.#paused) this.play();
    else this.pause();
  }

  next() {
    if (this.#disposed || !this.current) return;
    this.#skipDirection = 1;
    this.#resetSkip();
    this.#advance(1, !this.#paused);
  }

  previous() {
    if (this.#disposed || !this.current) return;
    if (this.#currentTime > RESTART_THRESHOLD_SECONDS || this.#queue.index === 0) {
      this.#finishListen();
      return this.seek(0);
    }
    this.#skipDirection = -1;
    this.#resetSkip();
    this.#advance(-1, !this.#paused);
  }

  seek(seconds: number) {
    if (this.#disposed || !this.current) return;
    this.#listenPosition = undefined;
    this.#currentTime = seconds;
    this.#savePosition();
    if (this.#loaded) this.#host.seek(seconds);
  }

  stop() {
    if (this.#disposed) return;
    this.#finishListen();
    if (this.#loaded) {
      this.#loaded = false;
      this.#host.unload();
    }
    this.#queue = emptyQueue;
    this.#skipDirection = 1;
    this.#resetSkip();
    this.#paused = true;
    this.#currentTime = 0;
    this.#mediaDuration = 0;
    this.#host.setMediaDisplay(null);
    this.#clearStorage();
  }

  toggleShuffle() {
    if (this.#disposed) return;
    this.#queue = toggleQueueShuffle(this.#queue, this.#random);
    this.#saveQueue();
  }

  toggleRepeat() {
    if (this.#disposed) return;
    this.#queue = toggleQueueRepeat(this.#queue);
    this.#saveQueue();
  }

  dispose() {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#teardown();
    if (this.#loaded) {
      this.#loaded = false;
      this.#host.unload();
    }
    this.#host.setMediaDisplay(null);
  }

  #callbacks(): PlayerHostCallbacks {
    return {
      audio: {
        playing: () => {
          if (this.#disposed) return;
          this.#paused = false;
        },
        paused: () => {
          if (this.#disposed) return;
          this.#paused = true;
          this.#savePosition();
        },
        time: (seconds) => {
          if (this.#disposed) return;
          this.#currentTime = seconds;
          const recording = this.current?.recording;
          if (recording && !this.#paused) this.#recordProgress(recording.id, seconds);
        },
        loaded: (duration) => {
          if (this.#disposed) return;
          this.#resetSkip();
          if (duration !== undefined) {
            this.#mediaDuration = Number.isFinite(duration) ? duration : 0;
          }
        },
        duration: (seconds) => {
          if (this.#disposed) return;
          this.#mediaDuration = Number.isFinite(seconds) ? seconds : 0;
        },
        ended: () => {
          if (this.#disposed) return;
          this.#skipDirection = 1;
          this.#resetSkip();
          this.#advance(1, true);
        },
        error: () => {
          if (this.#disposed) return;
          if (this.#paused || !this.current || this.#failedCount >= this.#queue.entries.length) {
            this.#loaded = false;
            return;
          }
          if (this.#failedCount === 0) this.#failedFrom = this.#queue.index;
          this.#failedCount++;
          const next =
            this.#failedCount < this.#queue.entries.length
              ? stepQueue(this.#queue, this.#skipDirection)
              : undefined;
          if (!next) {
            this.#failedCount = this.#queue.entries.length;
            this.#load({ ...this.#queue, index: this.#failedFrom ?? this.#queue.index }, false);
            return;
          }
          this.#load(
            next.queue,
            next.wrapped ? !this.#paused && this.#queue.repeat : !this.#paused,
          );
        },
        autoplayBlocked: () => {
          if (this.#disposed) return;
          this.#paused = true;
        },
      },
      page: {
        hidden: () => {
          if (this.#disposed) return;
          this.#savePosition();
        },
        unload: () => {
          if (this.#disposed) return;
          this.#finishListen();
        },
      },
      remote: {
        play: () => this.play(),
        pause: () => this.pause(),
        next: () => this.next(),
        previous: () => this.previous(),
        seek: (seconds) => this.seek(seconds),
      },
    };
  }

  #advance(delta: 1 | -1, play: boolean) {
    const next = stepQueue(this.#queue, delta);
    if (!next) return;
    this.#load(next.queue, next.wrapped ? play && this.#queue.repeat : play);
  }

  #resetSkip() {
    this.#failedCount = 0;
    this.#failedFrom = undefined;
  }

  #load(queue: Queue, play: boolean, at = 0) {
    this.#finishListen();
    this.#queue = queue;
    const { recording, release } = this.current!;

    this.#currentTime = at;
    this.#mediaDuration = 0;
    this.#paused = !play;

    this.#host.setMediaDisplay({
      title: recordingTitle(recording),
      artist: creditName(creditOf(recording.credits, "artist")),
      release: releaseTitle(release),
      coverUrl: releaseCoverUrl(release),
      duration: recording.duration_ms == null ? null : recording.duration_ms / 1000,
    });
    this.#saveQueue();
    this.#savePosition();

    if (play) {
      this.#loaded = true;
      this.#host.play({ url: recordingStreamUrl(recording), at });
    } else if (this.#loaded) {
      this.#loaded = false;
      this.#host.unload();
    }
  }

  #recordProgress(recordingId: string, position: number) {
    if (this.#listen && this.#listen.recordingId !== recordingId) {
      this.#finishListen();
    }
    if (!this.#listen) {
      this.#listen = { recordingId, startedAt: this.#now(), playedSeconds: 0 };
    } else if (this.#listenPosition !== undefined) {
      const delta = Math.max(position - this.#listenPosition, 0);
      this.#listen = { ...this.#listen, playedSeconds: this.#listen.playedSeconds + delta };
    }
    this.#listenPosition = position;
  }

  #finishListen() {
    const listen = this.#listen;
    this.#listen = undefined;
    this.#listenPosition = undefined;
    if (listen) this.#host.sendListen(listen);
  }

  #now(): Date {
    return this.#host.now ? this.#host.now() : new Date();
  }

  #random = (): number => {
    return this.#host.random ? this.#host.random() : Math.random();
  };

  #readStorage<T>(slot: StorageSlot, schema: z.ZodType<T>): T | undefined {
    try {
      const raw = this.#host.readStorage(slot);
      if (raw === null) return undefined;
      return schema.safeParse(JSON.parse(raw)).data;
    } catch {
      return undefined;
    }
  }

  #writeStorage(slot: StorageSlot, value: unknown) {
    try {
      this.#host.writeStorage(slot, JSON.stringify(value));
    } catch {
      // Storage can be full or blocked; playback works without it.
    }
  }

  #clearStorage() {
    try {
      this.#host.clearStorage();
    } catch {
      // Storage can be blocked; playback works without it.
    }
  }

  #saveQueue() {
    if (this.current) this.#writeStorage("queue", this.#queue);
  }

  #savePosition() {
    if (this.current) this.#writeStorage("position", this.#currentTime);
  }
}
