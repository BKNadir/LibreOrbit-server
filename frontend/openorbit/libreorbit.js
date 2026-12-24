/* LibreOrbit only: this copy of the interface refuses any other server (OpenOrbit's Python panel included).
 * OpenOrbit's panel answers with "Server: DarkOrbitPanel/... Python/..."; LibreOrbit's panel sends no Server header.
 * The page stays hidden until /api/ping has answered from LibreOrbit. */
(function () {
  'use strict';
  const hide = document.createElement('style');
  hide.id = 'libreorbit-guard';
  hide.textContent = 'body{visibility:hidden}';
  document.head.appendChild(hide);
  const refuse = () => {
    window.stop && window.stop();
    document.documentElement.innerHTML =
      '<head><meta charset="utf-8"><title>LibreOrbit</title></head>' +
      '<body style="background:#0b1020;color:#e8ecf5;font:16px/1.5 system-ui,sans-serif;display:flex;' +
      'align-items:center;justify-content:center;height:100vh;margin:0;text-align:center">' +
      '<div><h1 style="font-size:22px">Cette interface ne fonctionne qu’avec LibreOrbit</h1>' +
      '<p>This interface only works with LibreOrbit.</p>' +
      '<p style="opacity:.7">Lancez le panneau de LibreOrbit (<code>libreorbit panel</code> ou ' +
      '<code>libreorbit serve</code>).</p></div></body>';
  };
  if (location.protocol !== 'http:' && location.protocol !== 'https:') { refuse(); return; }
  window.fetch('/api/ping', { cache: 'no-store' }).then((r) => {
    const server = (r.headers.get('server') || '').toLowerCase();
    if (!r.ok || server.includes('python') || server.includes('darkorbitpanel')) { refuse(); return; }
    return r.json().then((j) => {
      if (!j || j.panel !== 'darkorbit') { refuse(); return; }
      hide.remove();
    });
  }).catch(refuse);
})();

/* LibreOrbit adaptation layer for OpenOrbit's panel UI.
 *
 * Every request goes to the Rust panel (lo-panel); a route it does not have yet answers 404 "not ported", shown as a clear message.
 * The pages that depend on such routes are hidden. The game server is started by `libreorbit serve`, the game by LibreOrbit-client. */
(function () {
  'use strict';
  const PAGES_OFF = new Set(['friend', 'manage', 'bots', 'client', 'pilot', 'shop', 'hangar', 'skylab', 'auction']);
  const realFetch = window.fetch.bind(window);
  const json = (body, code) => new Response(JSON.stringify(body), {
    status: code, headers: { 'Content-Type': 'application/json; charset=utf-8' },
  });
  window.fetch = async function (input, init) {
    const r = await realFetch(input, init);
    const path = new URL(typeof input === 'string' ? input : input.url, location.href).pathname;
    if (!path.startsWith('/api/')) return r;
    if (r.status === 404) {
      const d = await r.clone().json().catch(() => null);
      if (d && d.error === 'not ported') return json({ error: 'Not ported in LibreOrbit yet: ' + path }, 501);
    }
    if (path === '/api/panel_settings' && r.ok) {
      const d = await r.clone().json().catch(() => null);
      // the setup wizard looks for the game client, which belongs to LibreOrbit-client: skip it
      if (d) return json(Object.assign(d, { setup_done: true, lang: d.lang || 'en' }), 200);
    }
    return r;
  };

  function decorate() {
    document.title = 'LibreOrbit Panel';
    const brand = document.querySelector('.brand-name');
    if (brand) brand.textContent = 'LIBREORBIT';
    document.querySelectorAll('#nav button[data-page]').forEach(b => {
      if (PAGES_OFF.has(b.dataset.page)) b.style.display = 'none';
    });
    const game = document.getElementById('nav-game');
    if (game) game.style.display = 'none';
  }
  document.addEventListener('DOMContentLoaded', function () {
    decorate();
    const nav = document.getElementById('nav');
    if (nav) new MutationObserver(decorate).observe(nav, { childList: true });
  });
})();
