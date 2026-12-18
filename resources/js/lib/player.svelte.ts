import { browserHost } from "@/lib/player/browser";
import { Player, type QueuedRecording } from "@/lib/player/player.svelte";

export type { QueuedRecording };

export const player = new Player(browserHost);
