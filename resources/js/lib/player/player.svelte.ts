import { z } from "zod";

import {
  creditName,
  creditOf,
  recordingStreamUrl,
  recordingTitle,
  releaseCoverUrl,
  releaseTitle,
  type Recording,
  type Release,
} from "@/lib/library";

export type QueuedRecording = { recording: Recording; release: Release };

type QueueEntry = QueuedRecording & { key: number; position: number };

type Listen = {
  readonly recordingId: string;
  readonly startedAt: Date;
  readonly playedSeconds: number;
};

type MediaDisplay = {
  readonly title: string;
  readonly artist: string;
  readonly release: string;
  readonly coverUrl: string | null;
};

export type StorageSlot = "queue" | "position";

type PlayerControls = {
  play(): void;
  pause(): void;
  next(): void;
  previous(): void;
  seek(seconds: number): void;
};

type HostEvent =
  | { readonly type: "playing" }
  | { readonly type: "paused" }
  | { readonly type: "time"; readonly seconds: number }
  | { readonly type: "loaded"; readonly duration?: number }
  | { readonly type: "duration"; readonly seconds: number }
  | { readonly type: "ended" }
  | { readonly type: "error" }
  | { readonly type: "hidden" }
  | { readonly type: "unload" };

type HostCommand =
  | { readonly type: "play"; readonly stream?: { readonly url: string; readonly at: number } }
  | { readonly type: "pause" }
  | { readonly type: "seek"; readonly seconds: number }
  | { readonly type: "unload" }
  | { readonly type: "mediaDisplay"; readonly display: MediaDisplay }
  | { readonly type: "mediaPosition"; readonly duration: number; readonly position: number }
  | { readonly type: "store"; readonly slot: StorageSlot; readonly value: string }
  | { readonly type: "listen"; readonly listen: Listen };

type HostConnection = {
  readonly stored?: Partial<Record<StorageSlot, string | null>>;
  dispatch?(command: HostCommand): void;
  now?(): Date;
  random?(): number;
};

export type PlayerHost = (
  emit: (event: HostEvent) => void,
  controls: PlayerControls,
) => HostConnection;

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

function finiteDuration(seconds: number): number {
  return Number.isFinite(seconds) && seconds > 0 ? seconds : 0;
}

function readStored<T>(raw: string | null | undefined, schema: z.ZodType<T>): T | undefined {
  if (raw == null) return undefined;
  try {
    return schema.safeParse(JSON.parse(raw)).data;
  } catch {
    return undefined;
  }
}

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
  #connection: HostConnection;
  #loaded = false;

  #queue = $state.raw<Queue>(emptyQueue);
  #playing = $state(false);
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

  get playing() {
    return this.#playing;
  }

  get currentTime() {
    return this.#currentTime;
  }

  constructor(host: PlayerHost) {
    this.#connection = host((event) => this.#onEvent(event), this);

    const queue = readStored(this.#connection.stored?.queue, queueSchema);
    if (queue) {
      const position = readStored(this.#connection.stored?.position, positionSchema) ?? 0;
      this.#load(queue, false, position);
    }
  }

  playNext(recordings: Array<QueuedRecording>) {
    if (recordings.length === 0) return;
    if (!this.current) return this.#startQueue(recordings, 0);
    this.#queue = insertNext(this.#queue, recordings);
    this.#saveQueue();
  }

  playLast(recordings: Array<QueuedRecording>) {
    if (recordings.length === 0) return;
    if (!this.current) return this.#startQueue(recordings, 0);
    this.#queue = insertLast(this.#queue, recordings);
    this.#saveQueue();
  }

  remove(key: number) {
    this.#queue = removeFromQueue(this.#queue, key);
    this.#saveQueue();
  }

  play() {
    if (!this.current) return;
    if (!this.#loaded) {
      this.#resetSkip();
      return this.#load(this.#queue, true, this.#currentTime);
    }
    this.#playing = true;
    this.#connection.dispatch?.({ type: "play" });
  }

  pause() {
    this.#playing = false;
    if (this.#loaded) this.#connection.dispatch?.({ type: "pause" });
  }

  togglePlay(): void;
  togglePlay(recordings: Array<QueuedRecording>, start?: number): void;
  togglePlay(recordings?: Array<QueuedRecording>, start = 0) {
    if (recordings !== undefined) {
      if (start < 0 || start >= recordings.length) return;
      if (recordings[start].recording.id === this.current?.recording.id) {
        if (this.#playing) this.pause();
        else this.play();
        return;
      }
      this.#startQueue(recordings, start);
      return;
    }
    if (this.#playing) this.pause();
    else this.play();
  }

  next() {
    if (!this.current) return;
    this.#skipDirection = 1;
    this.#resetSkip();
    this.#advance(1, this.#playing);
  }

  previous() {
    if (!this.current) return;
    if (this.#currentTime > RESTART_THRESHOLD_SECONDS || this.#queue.index === 0) {
      this.#finishListen();
      return this.seek(0);
    }
    this.#skipDirection = -1;
    this.#resetSkip();
    this.#advance(-1, this.#playing);
  }

  seek(seconds: number) {
    if (!this.current || !Number.isFinite(seconds)) return;
    const position = Math.max(0, seconds);
    this.#listenPosition = undefined;
    this.#currentTime = position;
    this.#savePosition();
    if (this.#loaded) {
      this.#connection.dispatch?.({ type: "seek", seconds: position });
      this.#syncMediaPosition();
    }
  }

  toggleShuffle() {
    this.#queue = toggleQueueShuffle(this.#queue, this.#random);
    this.#saveQueue();
  }

  toggleRepeat() {
    this.#queue = toggleQueueRepeat(this.#queue);
    this.#saveQueue();
  }

  #startQueue(recordings: Array<QueuedRecording>, start: number) {
    this.#skipDirection = 1;
    this.#resetSkip();
    this.#load(beginQueue(this.#queue, recordings, start, this.#random), true);
  }

  #onEvent(event: HostEvent) {
    if (event.type === "hidden") {
      this.#savePosition();
      return;
    }
    if (event.type === "unload") {
      this.#finishListen();
      return;
    }
    if (!this.#loaded) return;

    switch (event.type) {
      case "playing":
        this.#playing = true;
        this.#syncMediaPosition();
        break;
      case "paused":
        this.#playing = false;
        this.#savePosition();
        this.#syncMediaPosition();
        break;
      case "time": {
        if (!this.#playing || !Number.isFinite(event.seconds) || event.seconds < 0) return;
        this.#currentTime = event.seconds;
        if (this.current) this.#recordProgress(this.current.recording.id, event.seconds);
        break;
      }
      case "loaded":
        this.#resetSkip();
        if (event.duration !== undefined) {
          this.#mediaDuration = finiteDuration(event.duration);
        }
        this.#syncMediaPosition();
        break;
      case "duration":
        this.#mediaDuration = finiteDuration(event.seconds);
        this.#syncMediaPosition();
        break;
      case "ended":
        this.#skipDirection = 1;
        this.#resetSkip();
        this.#advance(1, true);
        break;
      case "error": {
        if (!this.#playing || !this.current || this.#failedCount >= this.#queue.entries.length) {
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
        this.#load(next.queue, next.wrapped ? this.#playing && this.#queue.repeat : this.#playing);
        break;
      }
    }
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
    this.#playing = play;

    this.#connection.dispatch?.({
      type: "mediaDisplay",
      display: {
        title: recordingTitle(recording),
        artist: creditName(creditOf(recording.credits, "artist")),
        release: releaseTitle(release),
        coverUrl: releaseCoverUrl(release),
      },
    });
    this.#saveQueue();
    this.#savePosition();

    if (play) {
      this.#loaded = true;
      this.#connection.dispatch?.({
        type: "play",
        stream: { url: recordingStreamUrl(recording), at },
      });
    } else if (this.#loaded) {
      this.#loaded = false;
      this.#connection.dispatch?.({ type: "unload" });
    }
    this.#syncMediaPosition();
  }

  #syncMediaPosition() {
    const duration = this.duration;
    if (!Number.isFinite(duration) || duration <= 0) return;
    this.#connection.dispatch?.({
      type: "mediaPosition",
      duration,
      position: Math.min(Math.max(this.#currentTime, 0), duration),
    });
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
    if (listen) {
      this.#connection.dispatch?.({
        type: "listen",
        listen: { ...listen, playedSeconds: Math.floor(listen.playedSeconds) },
      });
    }
  }

  #now(): Date {
    return this.#connection.now ? this.#connection.now() : new Date();
  }

  #random = (): number => {
    return this.#connection.random ? this.#connection.random() : Math.random();
  };

  #writeStorage(slot: StorageSlot, value: unknown) {
    try {
      this.#connection.dispatch?.({ type: "store", slot, value: JSON.stringify(value) });
    } catch {
      // Storage can be full or blocked; playback works without it.
    }
  }

  #saveQueue() {
    if (this.current) this.#writeStorage("queue", this.#queue);
  }

  #savePosition() {
    if (this.current) this.#writeStorage("position", this.#currentTime);
  }
}
