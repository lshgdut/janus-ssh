// Tailwind v4: the PostCSS plugin moved out of `tailwindcss` itself, and
// vendor prefixing is done by v4's own pipeline — `autoprefixer` is gone.
module.exports = {
  plugins: {
    "@tailwindcss/postcss": {},
  },
};
