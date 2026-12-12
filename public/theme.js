(function () {
    const root = document.documentElement;
    const saved = localStorage.getItem('theme');
    const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
    const initial = saved || (prefersDark ? 'dark' : 'light');

    function applyTheme(theme) {
        if (theme === 'light') {
            root.classList.add('light');
        } else {
            root.classList.remove('light');
        }
        const btn = document.getElementById('themeToggle');
        if (btn) {
            btn.setAttribute(
                'aria-label',
                theme === 'light' ? 'Switch to dark mode' : 'Switch to light mode'
            );
            btn.setAttribute(
                'title',
                theme === 'light' ? 'Switch to dark mode' : 'Switch to light mode'
            );
        }
        localStorage.setItem('theme', theme);
    }

    applyTheme(initial);

    document.addEventListener('DOMContentLoaded', function () {
        const btn = document.getElementById('themeToggle');
        applyTheme(root.classList.contains('light') ? 'light' : 'dark');
        if (btn) {
            btn.addEventListener('click', function () {
                const next = root.classList.contains('light') ? 'dark' : 'light';
                applyTheme(next);
            });
        }
    });
})();
