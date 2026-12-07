/* xtrackr browser snippet. Contract: docs/protocol.md. Never throws to the page. */
(function (w, d) {
  try {
    const stub = w.xt;
    if (stub && stub.l) return; // already loaded
    const loc = w.location, hist = w.history, IDLE = 18e5, KEY = 'xt_s';
    let cfg = null, consent = null, b = null, last = null, mem = null, link = null;

    const sp = new URLSearchParams(loc.search), utm = {};
    [['us', 'source'], ['um', 'medium'], ['uc', 'campaign'], ['ut', 'term'], ['ux', 'content']].forEach(([k, n]) => {
      const v = sp.get('utm_' + n);
      if (v) utm[k] = v;
    });
    // _xt always leaves the address bar; it is only sent on a request that has consent.
    const x = sp.get('_xt');
    if (x !== null) {
      if (/^[\da-f-]{36}$/i.test(x)) link = x;
      const u = new URL(loc.href);
      u.searchParams.delete('_xt');
      hist.replaceState(hist.state, '', u.href);
    }

    const uuid = () => {
      const c = w.crypto;
      if (c.randomUUID) return c.randomUUID();
      const a = c.getRandomValues(new Uint8Array(16));
      a[6] = (a[6] & 15) | 64;
      a[8] = (a[8] & 63) | 128;
      let s = '';
      for (let i = 0; i < 16; i++) s += (i == 4 || i == 6 || i == 8 || i == 10 ? '-' : '') + (a[i] + 256).toString(16).slice(1);
      return s;
    };

    // Session ID in sessionStorage, renewed after 30 minutes idle; memory if storage is blocked.
    const sid = (now) => {
      let s = null;
      try { s = JSON.parse(w.sessionStorage.getItem(KEY)); } catch (e) {}
      s = s || mem;
      if (!s || !(now - s.t <= IDLE)) s = { i: uuid() };
      s.t = now;
      mem = s;
      try { w.sessionStorage.setItem(KEY, JSON.stringify(s)); } catch (e) {}
      return s.i;
    };

    const ok = () => (consent === null ? !cfg.requireConsent : consent);
    const post = (p, o) =>
      w.fetch(cfg.endpoint + p, { method: 'POST', body: JSON.stringify(o), keepalive: true, credentials: 'include' });

    const send = (n, e) => {
      try {
        const t = Date.now(), c = ok();
        const body = { site: cfg.site, consent: c, events: [Object.assign({ id: uuid(), sid: sid(t), t, n, p: loc.pathname, sw: w.screen && w.screen.width }, utm, e)] };
        if (c && link) { body.link = link; link = null; }
        post('/e', body)
          .then((r) => (r.ok ? r.json() : null))
          .then((j) => { if (j) b = j.b || null; })
          .catch(() => {});
      } catch (e) {}
    };

    const pv = (r) => {
      if (!cfg || loc.pathname === last) return;
      last = loc.pathname;
      send('pageview', r ? { r } : {});
    };

    const api = {
      init(o) {
        if (cfg) return;
        cfg = Object.assign({ site: loc.hostname, requireConsent: false, linkDomains: [] }, o);
        pv(d.referrer);
      },
      consent(v) { consent = !!v; },
      event(n, o) { o = o || {}; send(String(n), { v: o.value, c: o.currency }); },
      order(o) { send('order', { o: String(o.id), v: o.value, c: o.currency }); },
      identify(o) {
        if (ok()) post('/i', { site: cfg.site, email: o.email, phone: o.phone }).catch(() => {});
      },
    };

    const xt = function (m) {
      try {
        if (api.hasOwnProperty(m) && (cfg || m == 'init' || m == 'consent')) api[m].apply(null, [].slice.call(arguments, 1));
      } catch (e) {}
    };
    xt.l = 1;
    xt.link = (u) => {
      try {
        if (cfg && b && ok()) {
          const v = new URL(u, loc.href);
          v.searchParams.set('_xt', b);
          return v.href;
        }
      } catch (e) {}
      return u;
    };

    ['pushState', 'replaceState'].forEach((k) => {
      const f = hist[k];
      hist[k] = function () {
        const r = f.apply(this, arguments);
        pv(); // send() catches its own errors
        return r;
      };
    });
    w.addEventListener('popstate', () => pv());

    const deco = (e) => {
      try {
        const a = cfg && e.target.closest && e.target.closest('a[href]');
        if (!a) return;
        const h = new URL(a.href, loc.href).hostname;
        if (h !== loc.hostname && cfg.linkDomains.some((s) => h === s || h.endsWith('.' + s))) a.href = xt.link(a.href);
      } catch (e) {}
    };
    d.addEventListener('click', deco, true);
    d.addEventListener('auxclick', deco, true);

    w.xt = xt;
    ((stub && stub.q) || []).forEach((a) => xt.apply(null, a));
  } catch (e) {}
})(window, document);
