(function () {
    const $ = (id) => document.getElementById(id);

    const urlInput = $('urlInput');
    const field = $('field');
    const pasteBtn = $('pasteBtn');
    const clearBtn = $('clearBtn');
    const downloadBtn = $('downloadBtn');
    const checkBtn = $('checkBtn');
    const inputError = $('inputError');
    const route = $('route');
    const routeHost = $('routeHost');
    const status = $('status');
    const errorNotice = $('errorNotice');
    const errorFallbackLink = $('errorFallbackLink');
    const fileCard = $('fileCard');
    const fileNote = $('fileNote');
    const codeOutput = $('codeOutput');
    const copyBtn = $('copyBtn');
    const recentSection = $('recentSection');
    const recentList = $('recentList');
    const toast = $('toast');
    const toastAction = $('toastAction');
    const tabs = Array.from(document.querySelectorAll('[role="tab"]'));

    const RECENT_KEY = 'anyflare_recent_v1';
    const RECENT_MAX = 5;
    const CHECK_TIMEOUT_MS = 30000;

    let outputMode = 'link';
    let file = null; // What the file panel is showing; `checked` once the proxy has answered.
    let activeCheck = null; // AbortController of the check in flight.
    let retryAsDownload = false;
    let toastTimer = null;
    let copyTimer = null;

    /* ---------- URLs and formatting ---------- */

    function parseLink(raw) {
        const trimmed = raw.trim();
        if (!trimmed || /\s/.test(trimmed)) return null;
        const hasScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed);
        try {
            const parsed = new URL(hasScheme ? trimmed : `https://${trimmed}`);
            if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
            // A bare word such as "hello" parses as a host, but is never a public one.
            if (!/[.:]/.test(parsed.hostname)) return null;
            return parsed;
        } catch {
            return null;
        }
    }

    function buildProxyUrl(parsedUrl) {
        return `${window.location.origin}/proxy?url=${encodeURIComponent(parsedUrl.toString())}`;
    }

    function safeDecode(text) {
        try {
            return decodeURIComponent(text);
        } catch {
            return text;
        }
    }

    function filenameFromUrl(parsedUrl) {
        const last = parsedUrl.pathname.split('/').filter(Boolean).pop();
        return last ? safeDecode(last) : 'download';
    }

    function filenameFromHeader(header) {
        if (!header) return null;
        const star = header.match(/filename\*\s*=\s*UTF-8''([^;]+)/i);
        if (star) return safeDecode(star[1].trim().replace(/^"|"$/g, ''));
        const plain = header.match(/filename\s*=\s*"([^"]+)"/i) || header.match(/filename\s*=\s*([^;]+)/i);
        return plain ? plain[1].trim().replace(/^"|"$/g, '') : null;
    }

    function formatBytes(bytes) {
        if (!Number.isFinite(bytes) || bytes < 0) return null;
        if (bytes < 1024) return `${bytes} B`;
        const units = ['KB', 'MB', 'GB', 'TB'];
        let value = bytes;
        let i = -1;
        while (value >= 1024 && i < units.length - 1) {
            value /= 1024;
            i++;
        }
        return `${value.toFixed(value < 10 ? 2 : 1)} ${units[i]}`;
    }

    function extensionLabel(filename) {
        const match = filename.match(/\.([a-z0-9]{1,5})$/i);
        return match ? match[1].toUpperCase() : 'FILE';
    }

    function isWebPage({ mime, filename }) {
        return mime === 'text/html' && !/\.x?html?$/i.test(filename);
    }

    /* ---------- Small UI helpers ---------- */

    function showToast(message, onUndo) {
        clearTimeout(toastTimer);
        $('toastText').textContent = message;
        toastAction.hidden = !onUndo;
        toastAction.onclick = onUndo
            ? () => {
                  onUndo();
                  toast.classList.remove('show');
              }
            : null;
        toast.classList.add('show');
        toastTimer = setTimeout(() => toast.classList.remove('show'), onUndo ? 7000 : 3500);
    }

    function setInputError(message) {
        inputError.textContent = message || '';
        field.classList.toggle('invalid', Boolean(message));
        if (message) urlInput.setAttribute('aria-invalid', 'true');
        else urlInput.removeAttribute('aria-invalid');
    }

    function setBusy(mode) {
        for (const btn of [downloadBtn, checkBtn]) {
            // aria-disabled keeps keyboard focus on the button while it works.
            btn.setAttribute('aria-disabled', mode ? 'true' : 'false');
        }
        downloadBtn.textContent = mode === 'download' ? 'Checking…' : 'Download';
        checkBtn.textContent = mode === 'check' ? 'Checking…' : 'Check link';
    }

    function setRoute(state, host) {
        route.dataset.state = state;
        if (host !== undefined) {
            routeHost.textContent = host || 'File source';
            routeHost.title = host || '';
        }
    }

    /* ---------- File panel ---------- */

    function setFact(id, text, tone) {
        const el = $(id);
        el.textContent = text;
        el.className = tone || '';
    }

    function commandText() {
        if (!file) return '';
        if (outputMode === 'curl') return `curl -L -J -O "${file.proxyUrl}"`;
        if (outputMode === 'aria2c') {
            // The name can come from the remote server, so drop anything a shell would act on.
            const safeName = file.filename.replace(/["`$\\!%\/\r\n]/g, '_');
            return `aria2c -x 16 -s 16 -o "${safeName}" "${file.proxyUrl}"`;
        }
        return file.proxyUrl;
    }

    function hintText() {
        if (outputMode === 'curl') return 'Run it in a terminal. The file is saved to the current folder.';
        if (outputMode === 'aria2c') {
            return file && file.checked && !file.resumable
                ? "This source doesn't support ranges, so aria2c will use a single connection."
                : 'Run it in a terminal. Uses up to 16 connections when the source allows it.';
        }
        return 'Open it in any browser, or add it to a download manager.';
    }

    function renderOutput() {
        codeOutput.textContent = commandText();
        $('outputHint').textContent = hintText();
        clearTimeout(copyTimer);
        copyBtn.textContent = 'Copy';
    }

    function renderFile(next, checking) {
        file = next;
        errorNotice.hidden = true;
        $('fileName').textContent = file.filename;
        $('fileExt').textContent = extensionLabel(file.filename);
        fileNote.hidden = true;

        if (file.checked) {
            setFact('factSize', formatBytes(file.sizeBytes) || 'Not reported');
            setFact('factType', file.mime || 'Not reported');
            setFact('factResume', file.resumable ? 'Supported' : 'Not supported', file.resumable ? 'good' : '');
            if (isWebPage(file)) {
                fileNote.textContent =
                    'This link opens a web page, not a file. On that page, right-click the download button, copy its link address, and paste that here.';
                fileNote.hidden = false;
                $('fileExt').textContent = 'WEB';
            }
        } else {
            for (const id of ['factSize', 'factType', 'factResume']) {
                setFact(id, checking ? 'Checking…' : 'Not checked', 'pending');
            }
        }

        renderOutput();
        fileCard.hidden = false;
    }

    function uncheckedFile(parsed) {
        return {
            url: parsed.toString(),
            proxyUrl: buildProxyUrl(parsed),
            filename: filenameFromUrl(parsed),
            checked: false,
        };
    }

    /* ---------- Errors ---------- */

    function describeError(code, serverText) {
        const detail = (serverText || '').trim();
        // "Error: …" is the proxy refusing the request; "Upstream error …" is the file's own server.
        if (/^Error: /.test(detail) && detail.length < 220) {
            return {
                title: code === 401 ? 'This AnyDown server needs an access token' : "AnyDown can't fetch this link",
                message:
                    code === 401
                        ? 'Its owner has restricted who can use it. Ask them for access.'
                        : detail.replace(/^Error: /, ''),
                canForce: false,
            };
        }
        const known = {
            401: ['This file needs a sign-in', "AnyDown can't sign in for you. Look for a public link to the same file.", false],
            403: ['The source refused access', 'The link may have expired, or the source may block proxies. Copy a fresh link and try again.', true],
            404: ['The file is not there', 'The source has no file at this address. Check the link for typos or a missing part.', false],
            410: ['This link has expired', 'Go back to the source page and copy a new link.', false],
            429: ['The source is limiting requests', 'Wait a minute, then try again.', true],
        };
        if (known[code]) {
            const [title, message, canForce] = known[code];
            return { title, message: `${message} (HTTP ${code})`, canForce };
        }
        if (code >= 500) {
            return {
                title: "The source isn't responding properly",
                message: `Its server may be down for the moment. Try again shortly. (HTTP ${code})`,
                canForce: true,
            };
        }
        return { title: "The link couldn't be opened", message: `The source answered with HTTP ${code}.`, canForce: true };
    }

    function showError({ title, message, canForce }, proxyUrl) {
        file = null;
        fileCard.hidden = true;
        $('errorTitle').textContent = title;
        $('errorMsg').textContent = message;
        errorFallbackLink.hidden = !canForce;
        errorFallbackLink.href = proxyUrl;
        errorNotice.hidden = false;
        status.textContent = `${title}. ${message}`;
        setRoute('error');
    }

    /* ---------- Checking and downloading ---------- */

    async function probe(parsed, signal) {
        const proxyUrl = buildProxyUrl(parsed);
        let resp = await fetch(proxyUrl, { method: 'HEAD', signal });

        // Some servers reject HEAD, and HEAD errors carry no explanation, so ask for one byte instead.
        if ([400, 401, 403, 404, 405, 500, 501].includes(resp.status)) {
            resp = await fetch(proxyUrl, { headers: { Range: 'bytes=0-0' }, signal });
        }

        if (!resp.ok) {
            return { error: describeError(resp.status, await resp.text().catch(() => '')) };
        }
        if (resp.body) resp.body.cancel().catch(() => {});

        const length = resp.headers.get('content-length');
        const rangeTotal = (resp.headers.get('content-range') || '').match(/\/(\d+)$/);
        let sizeBytes = NaN;
        if (resp.status === 206) {
            if (rangeTotal) sizeBytes = Number(rangeTotal[1]);
        } else if (length !== null) {
            sizeBytes = Number(length);
        }

        return {
            url: parsed.toString(),
            proxyUrl,
            filename: filenameFromHeader(resp.headers.get('content-disposition')) || filenameFromUrl(parsed),
            sizeBytes,
            mime: (resp.headers.get('content-type') || '').split(';')[0].trim().toLowerCase(),
            resumable:
                resp.status === 206 || (resp.headers.get('accept-ranges') || '').toLowerCase().includes('bytes'),
            checked: true,
        };
    }

    function startDownload() {
        const a = document.createElement('a');
        a.href = file.proxyUrl;
        a.download = file.filename;
        document.body.appendChild(a);
        a.click();
        a.remove();
        setRoute('sent');
        showToast(`Sent to your browser: ${file.filename}`);
    }

    function cancelCheck() {
        if (activeCheck) activeCheck.abort();
        activeCheck = null;
        setBusy(null);
    }

    async function run(shouldDownload) {
        const parsed = parseLink(urlInput.value);
        if (!parsed) {
            setInputError(
                urlInput.value.trim()
                    ? "That doesn't look like a web link. It should start with http:// or https://."
                    : 'Paste a file link first.'
            );
            urlInput.focus();
            return;
        }

        // Already checked: no reason to make the visitor wait again.
        if (shouldDownload && file && file.checked && file.url === parsed.toString()) {
            startDownload();
            return;
        }

        cancelCheck();
        const controller = new AbortController();
        activeCheck = controller;
        let timedOut = false;
        const timer = setTimeout(() => {
            timedOut = true;
            controller.abort();
        }, CHECK_TIMEOUT_MS);

        retryAsDownload = shouldDownload;
        setInputError(null);
        setBusy(shouldDownload ? 'download' : 'check');
        setRoute('checking', parsed.hostname);
        renderFile(uncheckedFile(parsed), true);
        status.textContent = 'Checking link';

        try {
            const result = await probe(parsed, controller.signal);
            if (activeCheck !== controller) return;
            if (result.error) {
                showError(result.error, buildProxyUrl(parsed));
                return;
            }
            renderFile(result);
            setRoute('ok');
            status.textContent = `${result.filename}, ${formatBytes(result.sizeBytes) || 'size not reported'}, resume ${
                result.resumable ? 'supported' : 'not supported'
            }`;
            if (!isWebPage(result)) {
                saveRecent({ url: result.url, filename: result.filename, host: parsed.hostname });
            }
            if (shouldDownload) startDownload();
        } catch {
            if (activeCheck !== controller) return; // Replaced by newer input.
            showError(
                timedOut
                    ? { title: 'The source took too long to answer', message: 'It may be busy. Try again, or start the download and let it wait.', canForce: true }
                    : { title: "AnyDown can't be reached", message: 'Check your internet connection, then try again.', canForce: false },
                buildProxyUrl(parsed)
            );
        } finally {
            clearTimeout(timer);
            if (activeCheck === controller) {
                activeCheck = null;
                setBusy(null);
            }
        }
    }

    /* ---------- Input ---------- */

    function syncInput() {
        cancelCheck();
        setInputError(null);
        status.textContent = '';
        errorNotice.hidden = true;

        const hasText = urlInput.value.trim().length > 0;
        pasteBtn.hidden = hasText;
        clearBtn.hidden = !hasText;

        const parsed = parseLink(urlInput.value);
        if (!parsed) {
            file = null;
            fileCard.hidden = true;
            setRoute('idle', '');
            return;
        }
        setRoute('ready', parsed.hostname);
        renderFile(uncheckedFile(parsed));
    }

    // A pasted or picked link is complete, so check it right away. Typing never triggers a request.
    function useLink(text) {
        urlInput.value = text.trim();
        syncInput();
        run(false);
    }

    urlInput.addEventListener('input', (e) => {
        syncInput();
        if (e.inputType === 'insertFromPaste' && parseLink(urlInput.value)) run(false);
    });

    pasteBtn.addEventListener('click', async () => {
        urlInput.focus();
        try {
            const text = await navigator.clipboard.readText();
            if (text.trim()) useLink(text);
            else showToast('Your clipboard is empty');
        } catch {
            showToast('Your browser blocked clipboard access. Paste with the keyboard instead.');
        }
    });

    clearBtn.addEventListener('click', () => {
        urlInput.value = '';
        syncInput();
        urlInput.focus();
    });

    $('downloadForm').addEventListener('submit', (e) => {
        e.preventDefault();
        if (downloadBtn.getAttribute('aria-disabled') !== 'true') run(true);
        else if (activeCheck && !retryAsDownload) run(true); // Upgrade a running check to a download.
    });

    checkBtn.addEventListener('click', () => {
        if (checkBtn.getAttribute('aria-disabled') !== 'true') run(false);
    });

    $('retryBtn').addEventListener('click', () => run(retryAsDownload));

    // Paste or drop a link anywhere on the page.
    document.addEventListener('paste', (e) => {
        if (e.target instanceof HTMLInputElement) return;
        const text = e.clipboardData && e.clipboardData.getData('text');
        if (text && parseLink(text)) {
            e.preventDefault();
            useLink(text);
        }
    });

    document.addEventListener('dragover', (e) => {
        if (e.dataTransfer && e.dataTransfer.types.includes('text/uri-list')) {
            e.preventDefault();
            field.classList.add('drop');
        }
    });
    document.addEventListener('dragleave', (e) => {
        if (!e.relatedTarget) field.classList.remove('drop');
    });
    document.addEventListener('drop', (e) => {
        field.classList.remove('drop');
        const text = e.dataTransfer && e.dataTransfer.getData('text/uri-list');
        const first = text && text.split(/\r?\n/).find((line) => line && !line.startsWith('#'));
        if (first) {
            e.preventDefault();
            useLink(first);
        }
    });

    document.addEventListener('keydown', (e) => {
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
            e.preventDefault();
            urlInput.focus();
            urlInput.select();
        }
    });

    /* ---------- Output tabs ---------- */

    function selectTab(tab) {
        outputMode = tab.dataset.mode;
        for (const t of tabs) {
            const selected = t === tab;
            t.setAttribute('aria-selected', String(selected));
            t.tabIndex = selected ? 0 : -1;
        }
        $('outputPanel').setAttribute('aria-labelledby', tab.id);
        renderOutput();
    }

    tabs.forEach((tab, i) => {
        tab.addEventListener('click', () => selectTab(tab));
        tab.addEventListener('keydown', (e) => {
            const target = {
                ArrowRight: (i + 1) % tabs.length,
                ArrowLeft: (i - 1 + tabs.length) % tabs.length,
                Home: 0,
                End: tabs.length - 1,
            }[e.key];
            if (target === undefined) return;
            e.preventDefault();
            selectTab(tabs[target]);
            tabs[target].focus();
        });
    });

    copyBtn.addEventListener('click', async () => {
        try {
            await navigator.clipboard.writeText(commandText());
            copyBtn.textContent = 'Copied';
            status.textContent = 'Copied';
            clearTimeout(copyTimer);
            copyTimer = setTimeout(() => {
                copyBtn.textContent = 'Copy';
            }, 1800);
        } catch {
            const range = document.createRange();
            range.selectNodeContents(codeOutput);
            const selection = window.getSelection();
            selection.removeAllRanges();
            selection.addRange(range);
            showToast('Your browser blocked copying. The text is selected, so copy it with the keyboard.');
        }
    });

    /* ---------- Recent links ---------- */

    function loadRecent() {
        try {
            const items = JSON.parse(localStorage.getItem(RECENT_KEY) || '[]');
            return Array.isArray(items) ? items.filter((item) => item && typeof item.url === 'string') : [];
        } catch {
            return [];
        }
    }

    function storeRecent(items) {
        try {
            localStorage.setItem(RECENT_KEY, JSON.stringify(items.slice(0, RECENT_MAX)));
        } catch {}
        renderRecent();
    }

    function saveRecent(entry) {
        storeRecent([entry, ...loadRecent().filter((item) => item.url !== entry.url)]);
    }

    function renderRecent() {
        const items = loadRecent();
        recentSection.hidden = items.length === 0;
        recentList.replaceChildren(
            ...items.map((item) => {
                const li = document.createElement('li');

                const open = document.createElement('button');
                open.type = 'button';
                open.className = 'recent-open';
                open.title = item.url;
                const name = document.createElement('span');
                name.className = 'recent-name';
                name.textContent = item.filename || item.url;
                const host = document.createElement('span');
                host.className = 'recent-host';
                host.textContent = item.host || '';
                open.append(name, host);
                open.addEventListener('click', () => {
                    useLink(item.url);
                    window.scrollTo({ top: 0 });
                    downloadBtn.focus({ preventScroll: true });
                });

                const remove = document.createElement('button');
                remove.type = 'button';
                remove.className = 'quiet-btn';
                remove.textContent = 'Remove';
                remove.setAttribute('aria-label', `Remove ${item.filename || item.url}`);
                remove.addEventListener('click', () => {
                    const before = loadRecent();
                    storeRecent(before.filter((other) => other.url !== item.url));
                    showToast('Link removed', () => storeRecent(before));
                    (recentList.querySelector('.recent-open') || urlInput).focus({ preventScroll: true });
                });

                li.append(open, remove);
                return li;
            })
        );
    }

    $('clearRecentBtn').addEventListener('click', () => {
        const before = loadRecent();
        storeRecent([]);
        showToast('Recent links cleared', () => storeRecent(before));
        urlInput.focus({ preventScroll: true });
    });

    renderRecent();
    if (urlInput.value) syncInput(); // The browser may restore the field after a reload.
})();
