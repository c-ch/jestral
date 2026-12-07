import { createBrowserHost } from "@/lib/player/browser";
import { Player, type QueueEntry, type QueuedRecording } from "@/lib/player/player.svelte";

export type { QueueEntry, QueuedRecording };

export const player = new Player(createBrowserHost());
