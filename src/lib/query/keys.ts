export const qk = {
  profiles: {
    all: ["profiles"] as const,
    detail: (id: string) => ["profiles", id] as const,
  },
  tunnels: {
    all: ["tunnels"] as const,
  },
  projects: {
    all: ["projects"] as const,
  },
  hosts: {
    all: ["hosts"] as const,
    resolved: (alias: string) => ["hosts", "resolved", alias] as const,
    test: (alias: string) => ["hosts", "test", alias] as const,
  },
  settings: ["settings"] as const,
} as const;
