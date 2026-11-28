import type { Config } from 'tailwindcss';

export default {
  darkMode: 'class',
  content: ['./index.html', './src/**/*.{vue,js,ts,jsx,tsx}'],
  theme: {
    extend: {
      colors: {
        accent: 'var(--accent)',
        'accent-soft': 'var(--accent-soft)',
        'accent-fg': 'var(--accent-fg)',
        app: 'var(--bg-app)',
        sidebar: 'var(--bg-sidebar)',
        surface: 'var(--bg-surface)',
        'surface-muted': 'var(--bg-surface-muted)',
        elevated: 'var(--bg-elevated)',
        hairline: 'var(--border-hairline)',
        'hairline-strong': 'var(--border-strong)',
        ink: 'var(--text-primary)',
        'ink-secondary': 'var(--text-secondary)',
        'ink-muted': 'var(--text-muted)',
      },
      borderRadius: {
        control: '10px',
        card: '12px',
        panel: '14px',
      },
      boxShadow: {
        clarity: 'var(--shadow-card)',
      },
    },
  },
  plugins: [],
} satisfies Config;
