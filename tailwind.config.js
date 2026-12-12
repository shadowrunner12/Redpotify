/** @type {import('tailwindcss').Config} */
export default {
  content: ['./index.html', './src/**/*.{svelte,js,ts}'],
  theme: {
    extend: {
      colors: {
        rp: {
          red: '#E50914',
          redHover: '#FF1F2D',
          redMuted: '#991118',
          black: '#000000',
          base: '#0B0B0D',
          surface: '#141418',
          surfaceHover: '#1E1E24',
          border: '#24242C',
          text: '#FFFFFF',
          muted: '#B3B3BD',
        },
      },
    },
  },
  plugins: [],
};
