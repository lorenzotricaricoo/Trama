import js from '@eslint/js';
import prettier from 'eslint-config-prettier';
import reactHooks from 'eslint-plugin-react-hooks';
import { defineConfig, globalIgnores } from 'eslint/config';
import globals from 'globals';
import tseslint from 'typescript-eslint';
import noLiteralUiText from './eslint/no-literal-ui-text.js';

export default defineConfig([
  // `src/bindings.ts` is generated from Rust (docs/development/bindings.md).
  globalIgnores(['dist', 'src-tauri', 'src/bindings.ts']),
  {
    files: ['**/*.{ts,tsx,js,mjs}'],
    extends: [js.configs.recommended, tseslint.configs.recommended],
    languageOptions: { globals: { ...globals.browser, ...globals.node } },
  },
  {
    files: ['src/**/*.{ts,tsx}'],
    extends: [reactHooks.configs.flat['recommended-latest']],
  },
  {
    // User-facing text comes from the catalogs in locales/ (principle A5).
    files: ['src/**/*.tsx'],
    ignores: ['src/**/*.test.tsx'],
    plugins: { local: { rules: { 'no-literal-ui-text': noLiteralUiText } } },
    rules: { 'local/no-literal-ui-text': 'error' },
  },
  {
    // Commands are called through their generated wrappers, typed from Rust
    // (docs/development/bindings.md). Tests and their mocks may still reach `invoke`.
    files: ['src/**/*.{ts,tsx}'],
    ignores: ['src/**/*.test.{ts,tsx}', 'src/test/**'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          paths: [
            {
              name: '@tauri-apps/api/core',
              importNames: ['invoke'],
              message:
                'Call the command through `commands` from `src/bindings.ts`, typed from Rust (docs/development/bindings.md).',
            },
          ],
        },
      ],
    },
  },
  prettier,
]);
