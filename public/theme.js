(function () {
    const root = document.documentElement;
    const systemLight = window.matchMedia('(prefers-color-scheme: light)');

    function savedTheme() {
        try {
            return localStorage.getItem('theme');
        } catch {
            return null;
        }
    }

    function applyTheme(theme) {
        root.classList.toggle('light', theme === 'light');
        const btn = document.getElementById('themeToggle');
        if (btn) {
            const label = theme === 'light' ? 'Switch to dark mode' : 'Switch to light mode';
            btn.setAttribute('aria-label', label);
            btn.setAttribute('title', label);
        }
    }

    function currentTheme() {
        return savedTheme() || (systemLight.matches ? 'light' : 'dark');
    }

    applyTheme(currentTheme());

    // Follow the system until the visitor picks a theme themselves.
    systemLight.addEventListener('change', () => applyTheme(currentTheme()));

    document.addEventListener('DOMContentLoaded', () => {
        applyTheme(currentTheme());
        const btn = document.getElementById('themeToggle');
        if (!btn) return;
        btn.addEventListener('click', () => {
            const next = root.classList.contains('light') ? 'dark' : 'light';
            try {
                localStorage.setItem('theme', next);
            } catch {}
            applyTheme(next);
        });
    });
})();
