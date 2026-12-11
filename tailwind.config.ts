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
        'accent-text': 'var(--accent-text)',
        'active-bg': 'var(--active-bg)',
        'active-fg': 'var(--active-fg)',
        app: 'var(--bg-app)',
        sidebar: 'var(--bg-sidebar)',
        surface: 'var(--bg-surface)',
        'surface-muted': 'var(--bg-surface-muted)',
        'input-bg': 'var(--bg-input)',
        'hover-bg': 'var(--bg-hover)',
        elevated: 'var(--bg-elevated)',
        hairline: 'var(--border-hairline)',
        'border-soft': 'var(--border-soft)',
        'hairline-strong': 'var(--border-strong)',
        ink: 'var(--text-primary)',
        'ink-secondary': 'var(--text-secondary)',
        'ink-muted': 'var(--text-muted)',
        success: 'var(--color-success)',
        warning: 'var(--color-warning)',
        danger: 'var(--color-danger)',
        info: 'var(--color-info)',
      },
      borderRadius: {
        control: '10px',
        card: '12px',
        panel: '14px',
      },
      boxShadow: {
        clarity: 'var(--shadow-card)',
        tab: 'var(--shadow-tab)',
      },
      transitionDuration: {
        instant: 'var(--dur-instant)',
        fast: 'var(--dur-fast)',
        normal: 'var(--dur-normal)',
        smooth: 'var(--dur-smooth)',
      },
      transitionTimingFunction: {
        'out-expo': 'var(--ease-out-expo)',
        'in-out-std': 'var(--ease-in-out-std)',
        'spring-snappy': 'var(--ease-spring-snappy)',
        'spring-soft': 'var(--ease-spring-soft)',
        'spring-pop': 'var(--ease-spring-pop)',
      },
    },
  },
  plugins: [],
} satisfies Config;
