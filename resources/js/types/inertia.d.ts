import type { User } from "@/types/user";

declare module "@inertiajs/core" {
  export interface InertiaConfig {
    sharedPageProps: {
      user: User | null;
      status: string | null;
    };
  }
}
