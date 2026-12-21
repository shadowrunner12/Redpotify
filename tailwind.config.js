/** @type {import('tailwindcss').Config} */
export default {
  content: ['./index.html', './src/**/*.{svelte,js,ts}'],
  theme: {
    extend: {
      colors: {
        rp: {
          red: '#E50914',
          redHover: '#FF1F2D',
          redMuted: '#8B0E16',
          black: '#000000',
          base: '#121212',
          surface: '#181818',
          surfaceHover: '#282828',
          border: '#2A2A2A',
          text: '#FFFFFF',
          muted: '#B3B3B3',
        },
      },
    },
  },
  plugins: [],
};
