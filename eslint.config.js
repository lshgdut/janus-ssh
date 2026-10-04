// ESLint 9 flat config — placeholder.
//
// Lint is currently run via `tsc --noEmit` (see "lint" script in package.json).
// This file exists so ESLint 9 finds a valid flat-config entry point if anyone
// runs `npx eslint` directly. When the project adopts `@typescript-eslint` and
// `eslint-plugin-react`, plug the recommended presets in here. For now we lint
// no files (vite.config.ts / vitest.config.ts are TypeScript and ignored below).

export default [
  {
    ignores: [
      'node_modules/**',
      'dist/**',
      'src-tauri/**',
      'coverage/**',
      'src/**',
      '**/*.ts',
      '**/*.tsx',
      '**/*.cjs',
      '**/*.mjs',
    ],
  },
];