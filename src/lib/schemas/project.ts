import { z } from "zod";

/** Mirrors `domain::Project` — serde keeps the fields snake_case. */
export const ProjectSchema = z.object({
  id: z.string().uuid(),
  name: z.string(),
  color: z.string(),
  description: z.string().nullable(),
  order: z.number().int(),
  created_at: z.string().datetime(),
  updated_at: z.string().datetime(),
});
export type Project = z.infer<typeof ProjectSchema>;

/** Mirrors `domain::RunFailure`. */
export const RunFailureSchema = z.object({
  name: z.string(),
  error: z.string(),
});
export type RunFailure = z.infer<typeof RunFailureSchema>;

/** Mirrors `domain::RunReport`. */
export const RunReportSchema = z.object({
  changed: z.array(z.string()),
  skipped: z.array(z.string()),
  failed: z.array(RunFailureSchema),
});
export type RunReport = z.infer<typeof RunReportSchema>;

/** The colours a project may take — mirrors `domain::PROJECT_COLORS`. */
export const PROJECT_COLORS = [
  "slate",
  "blue",
  "green",
  "amber",
  "rose",
  "violet",
  "cyan",
  "orange",
] as const;
export type ProjectColor = (typeof PROJECT_COLORS)[number];
