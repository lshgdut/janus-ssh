import { clsx, type ClassValue } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

/**
 * Tell tailwind-merge about the type roles, radii, shadows and control
 * heights added in tailwind.config.cjs.
 *
 * The type roles matter most: tailwind-merge treats **any** `text-*` as a
 * colour, so `text-body` would be read as one and would drop `text-fg-1`
 * (or be dropped by it). Registering them under `font-size` — which is
 * matched before `text-color` — makes them sizes again.
 */
const twMerge = extendTailwindMerge({
  extend: {
    theme: {
      // `radius` — tailwind-merge v3 renamed the `borderRadius` theme group.
      radius: ["control", "panel", "dialog"],
      // Sizes driven by CSS variables: `h-control` and a caller's `h-8` have
      // to be able to override each other.
      spacing: ["control", "control-sm", "nav-row", "card-y"],
    },
    classGroups: {
      "font-size": [
        {
          text: [
            "badge",
            "caption",
            "body",
            "strong",
            "section",
            "title",
            "page",
            "metric",
          ],
        },
      ],
      shadow: [{ shadow: ["v7-sm", "v7-md", "v7-lg"] }],
      "min-h": [{ "min-h": ["card"] }],
    },
  },
});

export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
