// Run: node --test crates/xtrackr/assets/x.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import { webcrypto } from 'node:crypto';

const SRC = readFileSync(new URL('./x.js', import.meta.url), 'utf8');
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const B = '11111111-2222-4333-8444-555555555555';
const tick = () => new Promise((r) => setImmediate(r));

// A fake window just big enough for the snippet. queue: calls made before x.js loads.
function load(href, queue, opt = {}) {
  const loc = {};
  const setUrl = (u) => {
    const x = new URL(u, loc.href);
    Object.assign(loc, { href: x.href, pathname: x.pathname, search: x.search, hostname: x.hostname });
  };
  setUrl(href);
  const listeners = {};
  const on = (k, f) => (listeners[k] = listeners[k] || []).push(f);
  const fire = (k, e) => (listeners[k] || []).forEach((f) => f(e));
  const store = new Map();
  const sent = [];
  const replaced = [];
  const w = {
    location: loc,
    history: {
      state: null,
      pushState(s, _, u) { setUrl(u); },
      replaceState(s, _, u) { replaced.push(u); setUrl(u); },
    },
    sessionStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)) },
    crypto: opt.noRandomUUID ? { getRandomValues: (a) => webcrypto.getRandomValues(a) } : webcrypto,
    fetch: opt.fetch || (async (url, init) => {
      sent.push({ url, init, body: JSON.parse(init.body) });
      return { ok: true, json: async () => ({ b: B }) };
    }),
    screen: opt.noScreen ? undefined : { width: 1280 },
    addEventListener: on,
    URL,
    URLSearchParams,
  };
  w.window = w;
  // The snippet must not touch cookies or localStorage; record any access.
  const touched = [];
  w.document = {
    referrer: opt.referrer ?? '',
    addEventListener: on,
    get cookie() { touched.push('cookie'); return ''; },
    set cookie(v) { touched.push('cookie'); },
  };
  Object.defineProperty(w, 'localStorage', { get() { touched.push('localStorage'); return null; } });
  const ctx = vm.createContext(w);
  // The documented install stub, then the snippet.
  vm.runInContext("window.xt=window.xt||function(){(xt.q=xt.q||[]).push(arguments)};", ctx);
  for (const a of queue) w.xt(...a);
  vm.runInContext(SRC, ctx);
  const anchor = (href) => {
    const a = { href };
    a.closest = () => a;
    return a;
  };
  const click = (a) => fire('click', { target: a });
  return { w, xt: w.xt, touched, sent, store, replaced, fire, click, anchor, events: () => sent.filter((s) => s.url.endsWith('/e')).map((s) => s.body.events[0]) };
}

test('replays queued calls in order with the protocol payload shape', async () => {
  const p = load('https://shop.example/landing?utm_source=news&utm_medium=mail&utm_campaign=xmas&utm_term=shoes&utm_content=banner', [
    ['init', { endpoint: '/x' }],
    ['event', 'signup'],
    ['order', { id: 'A-1', value: 1999, currency: 'EUR' }],
  ], { referrer: 'https://ref.example/a' });
  await tick();
  assert.equal(p.sent.length, 3);
  for (const s of p.sent) {
    assert.equal(s.url, '/x/e');
    assert.equal(s.init.method, 'POST');
    assert.equal(s.init.keepalive, true);
    assert.equal(s.init.credentials, 'include');
    assert.equal(typeof s.init.body, 'string'); // sent as text/plain
    assert.equal(s.init.headers, undefined);
    assert.equal(s.body.site, 'shop.example');
    assert.equal(s.body.consent, true);
    assert.equal(s.body.events.length, 1);
  }
  const [pv, ev, or] = p.events();
  assert.deepEqual(Object.keys(pv).sort(), ['id', 'n', 'p', 'r', 'sid', 'sw', 't', 'uc', 'um', 'us', 'ut', 'ux'].sort());
  assert.equal(pv.n, 'pageview');
  assert.equal(pv.p, '/landing');
  assert.equal(pv.r, 'https://ref.example/a');
  assert.deepEqual([pv.us, pv.um, pv.uc, pv.ut, pv.ux, pv.sw], ['news', 'mail', 'xmas', 'shoes', 'banner', 1280]);
  assert.deepEqual([or.ut, or.sw], ['shoes', 1280]);
  assert.ok(Math.abs(pv.t - Date.now()) < 5000);
  assert.equal(ev.n, 'signup');
  assert.equal(ev.r, undefined);
  assert.deepEqual([or.n, or.o, or.v, or.c], ['order', 'A-1', 1999, 'EUR']);
  assert.ok(pv.sid && pv.sid === ev.sid && ev.sid === or.sid);
  assert.equal(p.w.xt, p.xt);
  assert.deepEqual(p.touched, []);
  // Loading twice does not double-install.
  vm.runInContext(SRC, vm.createContext(p.w));
  assert.equal(p.w.xt, p.xt);
});

test('client event IDs are unique v4 UUIDs, also without crypto.randomUUID', async () => {
  for (const noRandomUUID of [false, true]) {
    const p = load('https://shop.example/', [['init', { endpoint: '/x' }]], { noRandomUUID });
    for (let i = 0; i < 200; i++) p.xt('event', 'e');
    await tick();
    const ids = p.events().map((e) => e.id);
    assert.equal(ids.length, 201);
    assert.equal(new Set(ids).size, 201);
    for (const id of ids) assert.match(id, UUID);
    assert.match(p.events()[0].sid, UUID);
  }
});

test('session renews after 30 minutes idle', async () => {
  const p = load('https://shop.example/', [['init', { endpoint: '/x' }]]);
  const s1 = JSON.parse(p.store.get('xt_s'));
  p.store.set('xt_s', JSON.stringify({ i: s1.i, t: Date.now() - 29 * 60e3 }));
  p.xt('event', 'a');
  p.store.set('xt_s', JSON.stringify({ i: s1.i, t: Date.now() - 31 * 60e3 }));
  p.xt('event', 'b');
  await tick();
  const [pv, a, b] = p.events();
  assert.equal(a.sid, pv.sid);
  assert.notEqual(b.sid, pv.sid);
});

test('requireConsent: cookieless events, no identify, no link until consent', async () => {
  const p = load('https://shop.example/p?_xt=' + B, [
    ['init', { endpoint: '/x', requireConsent: true, linkDomains: ['other.example'] }],
    ['identify', { email: 'a@b.c' }],
  ]);
  await tick();
  assert.equal(p.sent.length, 1);
  assert.equal(p.sent[0].body.consent, false);
  assert.equal(p.sent[0].body.link, undefined);
  assert.equal(p.xt.link('https://other.example/'), 'https://other.example/');
  const a = p.anchor('https://other.example/x');
  p.click(a);
  assert.equal(a.href, 'https://other.example/x');

  p.xt('consent', true);
  p.xt('identify', { email: 'a@b.c', phone: '+1' });
  p.xt('event', 'e');
  p.xt('event', 'f');
  await tick();
  const i = p.sent.find((s) => s.url === '/x/i');
  assert.deepEqual(i.body, { site: 'shop.example', email: 'a@b.c', phone: '+1' });
  const es = p.sent.filter((s) => s.url === '/x/e');
  assert.equal(es[1].body.consent, true);
  assert.equal(es[1].body.link, B); // first request with consent carries the link
  assert.equal(es[2].body.link, undefined);

  p.xt('consent', false);
  p.xt('identify', { email: 'a@b.c' });
  p.xt('event', 'g');
  await tick();
  assert.equal(p.sent.filter((s) => s.url === '/x/i').length, 1);
  assert.equal(p.sent.at(-1).body.consent, false);
  assert.equal(p.xt.link('https://other.example/'), 'https://other.example/');
  assert.deepEqual(p.touched, []);
});

test('_xt is sent as link once and removed from the address bar', async () => {
  const p = load('https://shop.example/p?a=1&_xt=' + B + '#h', [['init', { endpoint: '/x' }]]);
  p.xt('event', 'e');
  await tick();
  assert.deepEqual(p.replaced, ['https://shop.example/p?a=1#h']);
  assert.equal(p.sent[0].body.link, B);
  assert.equal(p.sent[1].body.link, undefined);
  assert.equal(p.events().length, 2); // the replaceState did not add a pageview

  const bad = load('https://shop.example/p?_xt=nope', [['init', { endpoint: '/x' }]]);
  await tick();
  assert.deepEqual(bad.replaced, ['https://shop.example/p']);
  assert.equal(bad.sent[0].body.link, undefined);
});

test('xt.link and click decoration for linkDomains', async () => {
  const p = load('https://shop.example/', [['init', { endpoint: '/x', linkDomains: ['other.example'] }]]);
  assert.equal(p.xt.link('https://other.example/'), 'https://other.example/'); // ID not known yet
  await tick();
  assert.equal(p.xt.link('https://other.example/a?q=1'), 'https://other.example/a?q=1&_xt=' + B);
  const sub = p.anchor('https://pay.other.example/c');
  const foreign = p.anchor('https://notother.example/c');
  const self = p.anchor('/local');
  for (const a of [sub, foreign, self]) p.click(a);
  assert.equal(sub.href, 'https://pay.other.example/c?_xt=' + B);
  assert.equal(foreign.href, 'https://notother.example/c');
  assert.equal(self.href, '/local');
  p.click(p.anchor(sub.href)); // clicking again keeps a single _xt
  assert.equal(new URL(sub.href).searchParams.getAll('_xt').length, 1);
  p.fire('auxclick', { target: { closest: () => null } });
});

test('pageviews on pushState, replaceState and popstate when the path changes', async () => {
  const p = load('https://shop.example/', [['init', { endpoint: '/x' }]]);
  p.w.history.pushState({}, '', '/a');
  p.w.history.replaceState({}, '', '/a?x=1');
  p.w.history.replaceState({}, '', '/b');
  p.w.location.pathname = '/a';
  p.fire('popstate', {});
  p.fire('popstate', {});
  await tick();
  assert.deepEqual(p.events().map((e) => [e.n, e.p]), [
    ['pageview', '/'], ['pageview', '/a'], ['pageview', '/b'], ['pageview', '/a'],
  ]);
});

test('never throws to the page', async () => {
  const p = load('https://shop.example/', [['init', { endpoint: '/x' }]], {
    fetch() { throw new Error('boom'); },
  });
  p.xt('event', 'e');
  p.xt('order', null);
  p.xt('identify', null);
  p.xt('toString');
  p.xt.link({ toString() { throw new Error('x'); } });
  p.w.sessionStorage.getItem = () => { throw new Error('blocked'); };
  p.xt('event', 'f');
  const r = load('https://shop.example/', [['init', { endpoint: '/x' }]], {
    fetch: async () => { throw new Error('offline'); },
  });
  r.xt('event', 'e');
  await tick();
  const ns = load('https://shop.example/', [['init', { endpoint: '/x' }]], { noScreen: true });
  await tick();
  assert.equal(ns.events()[0].sw, undefined);
  // Events before init are dropped, not thrown.
  const q = load('https://shop.example/', [['event', 'early']]);
  await tick();
  assert.equal(q.sent.length, 0);
});
