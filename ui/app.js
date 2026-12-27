"use strict";
const invoke = window.__TAURI__.core.invoke;
const $ = (s) => document.querySelector(s);

const S = {
  tab: "wave", query: "", results: [], artists: [], playlists: [], find: "songs", busy: false, list: null, pages: [], saved: [], loggedIn: false,
  queue: [], index: -1, repeat: "off", radio: true, volume: 1, favs: [], lists: [],
  // Волна: включена ли, режим, с чего начали; что слушали; что скрыли.
  wave: { on: false, mode: "mix", start: [], mood: "", activity: "", lang: "", around: null }, stats: {}, banned: { tracks: [], artists: [] }, uncensored: true,
  // Версии, выбранные вручную: трек -> загрузка.
  versions: {},
  // Те же данные со временем изменений: по ним сливаются разные устройства.
  sync: null,
  // Плавный переход между треками, секунд; 0 — выключен.
  fade: 5,
  // Одинаковая громкость треков.
  level: true,
  // Ручной сдвиг строк текста: трек -> секунды.
  shifts: {},
  // Место для прослушанных песен, МБ; 0 — не сохранять.
  cacheMb: 1000,
  eq: { on: false, preset: "flat", gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
  // Искать ли новые версии и о какой уже сказали.
  updates: true, toldVersion: "",
};
let play = { playing: false, waiting: false, pos: 0, dur: 0 };
let engine, base, seeking = false, isAndroid = false;

// ---------- мелочи ----------
function el(tag, props = {}, ...kids) {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids.filter((k) => k != null));
  return e;
}
function icon(name) {
  const t = document.createElement("template");
  t.innerHTML = `<svg><use href="#i-${name}"/></svg>`;
  return t.content.firstChild;
}
const time = (s) => {
  s = Math.max(0, Math.floor(s || 0));
  const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, x = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${x}` : `${m}:${x}`;
};
let toastTimer;
function toast(msg) {
  $("#toast").textContent = msg;
  $("#toast").classList.add("on");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => $("#toast").classList.remove("on"), 4000);
}
let saveTimer;
function save() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    if (Sync.stamp(S.sync, S) | statsChanged()) syncSoon();
    const { queue, index, repeat, radio, volume, favs, lists, wave, stats, banned, uncensored, versions, sync, updates, toldVersion, fade, level, shifts, eq, cacheMb } = S;
    invoke("save_library", { library: { queue, index, repeat, radio, volume, favs, lists, wave, stats, banned, uncensored, versions, sync, updates, toldVersion, fade, level, shifts, eq, cacheMb } })
      .catch((e) => toast("Не удалось сохранить: " + e));
  }, 400);
}

// ---------- обновления ----------
const upd = { version: "", found: null, busy: false, pct: 0, error: "" };
/** `asked` — проверку попросил пользователь: тогда говорим и о том, что нового нет. */
async function checkUpdate(asked) {
  if (upd.busy || (!asked && !S.updates)) return;
  try {
    upd.found = await invoke("check_update"); upd.error = "";
    if (asked && !upd.found) toast("У вас последняя версия");
  } catch (e) { if (asked) toast(String(e)); return; }
  cloudChanged();
  // Сами напоминаем о каждой версии один раз; дальше она ждёт в «Аккаунте».
  if (!asked && upd.found && S.toldVersion !== upd.found.version && !dialog.open && !tune.open) {
    S.toldVersion = upd.found.version; save();
    choose(`Вышел Syren ${upd.found.version}${upd.found.notes ? "\n\n" + upd.found.notes : ""}`,
      [["Обновить", installUpdate], ["Позже", () => {}]]);
  }
}
async function installUpdate() {
  if (upd.busy) return;
  Object.assign(upd, { busy: true, pct: 0, error: "" });
  go("settings");
  $("#view").scrollTop = 0;
  try { await invoke("install_update"); } catch (e) { upd.error = String(e); toast(upd.error); }
  upd.busy = false; cloudChanged();
}
function updateView() {
  const row = (...b) => el("div", { className: "row" }, ...b);
  const out = [el("h1", { textContent: "Обновления" })];
  if (upd.busy) out.push(el("p", { id: "update-progress", textContent: `Скачиваю… ${upd.pct}%` }));
  else if (upd.found) out.push(el("p", { className: "notes", textContent: `Вышла версия ${upd.found.version}, у вас ${upd.version}.${upd.found.notes ? "\n\n" + upd.found.notes : ""}` }), row(button("Обновить", installUpdate, true)));
  else out.push(el("p", { textContent: `У вас версия ${upd.version}.` }), row(button("Проверить", () => checkUpdate(true))));
  if (upd.error) out.push(el("p", { textContent: "Ошибка: " + upd.error }));
  out.push(el("label", { className: "row" },
    el("input", { type: "checkbox", checked: S.updates, onchange: (e) => { S.updates = e.target.checked; save(); } }), "Проверять при запуске"));
  return out;
}

// ---------- синхронизация через Google Диск ----------
/** `on`: null — в этой сборке её нет, false — не подключена, true — работает. */
const cloud = { on: null, waiting: false, busy: false, tag: "", at: 0, error: "", timer: 0, last: 0 };
/** Дослушанные и пропущенные треки тоже повод обменяться данными. */
function statsChanged() {
  const last = Object.values(S.stats).reduce((m, s) => Math.max(m, s.last), 0), changed = last > cloud.last;
  cloud.last = last;
  return changed;
}
function syncSoon(ms = 20000) {
  if (!cloud.on) return;
  clearTimeout(cloud.timer);
  cloud.timer = setTimeout(syncNow, ms);
}
const localDoc = () => ({ ...S.sync, stats: S.stats });
function takeDoc(merged) {
  const old = S.versions, data = Sync.read(merged);
  Object.assign(S, data);
  const { stats, ...rest } = merged;
  S.sync = rest;
  statsChanged();
  for (const id of new Set([...Object.keys(old), ...Object.keys(S.versions)]))
    if (old[id] !== S.versions[id]) invoke("choose_version", { id, version: S.versions[id] ?? null }).catch(() => {});
  if (S.list && !S.lists.some((l) => l.id === S.list)) S.list = null;
  save(); drawBar();
  // Открытый поиск и текст в нём не трогаем.
  if (!S.pages.length && S.tab !== "search" && !dialog.open && !tune.open) draw();
}
async function syncNow() {
  clearTimeout(cloud.timer);
  if (!cloud.on || cloud.busy) return;
  cloud.busy = true; cloudChanged();
  try {
    const { docs, tag } = await invoke("drive_pull", { known: cloud.tag });
    // Пока качали, медиатека могла измениться: берём её нынешнее состояние.
    Sync.stamp(S.sync, S);
    let local = localDoc(), remote = null;
    for (const d of docs) { const doc = JSON.parse(d); remote = remote ? Sync.merge(remote, doc) : doc; }
    const merged = remote ? Sync.merge(local, remote) : Sync.merge(local, local);
    if (remote && !Sync.same(merged, local)) takeDoc(merged);
    const sent = JSON.stringify(merged);
    const need = docs.length !== 1 ? docs.length > 1 || !tag || sent !== cloud.sent : !Sync.same(merged, remote);
    cloud.tag = need ? await invoke("drive_push", { doc: sent }) : tag;
    cloud.sent = sent; cloud.at = Date.now(); cloud.error = "";
  } catch (e) {
    cloud.error = String(e.message || e);
    cloud.on = await invoke("drive_connected").catch(() => cloud.on);
  }
  cloud.busy = false; cloudChanged();
}
function cloudChanged() {
  // Причина неудачи должна быть видна, даже если открыт другой экран.
  if (cloud.error && cloud.error !== cloud.told) toast(cloud.error);
  cloud.told = cloud.error;
  if (S.tab === "settings" && !S.pages.length && !dialog.open && !tune.open) draw();
}
async function cloudConnect() {
  cloud.waiting = true; cloud.error = ""; cloudChanged();
  try { cloud.on = await invoke("drive_connect"); } catch (e) { cloud.error = String(e); }
  cloud.waiting = false; cloudChanged();
  if (cloud.on) { toast("Google Диск подключён"); syncNow(); }
}
function cloudView() {
  if (cloud.on === null) return [];
  const out = [el("h1", { textContent: "Синхронизация" })];
  const row = (...b) => el("div", { className: "row" }, ...b);
  if (cloud.waiting) out.push(el("p", { textContent: "Разрешите доступ в браузере и вернитесь сюда." }), row(button("Отмена", () => invoke("drive_cancel"))));
  else if (!cloud.on) out.push(el("p", { textContent: "Избранное, плейлисты и «Моя волна» станут общими на всех ваших устройствах. Они хранятся на вашем Google Диске в скрытой папке плеера; остальные файлы Диска ему недоступны." }),
    row(button("Подключить Google Диск", cloudConnect, true)));
  else out.push(el("p", { textContent: cloud.busy ? "Синхронизирую…" : cloud.at ? "Синхронизировано в " + new Date(cloud.at).toLocaleTimeString("ru", { hour: "2-digit", minute: "2-digit" }) : "Google Диск подключён." }),
    row(button("Синхронизировать", syncNow, true), button("Отключить", async () => {
      try { await invoke("drive_disconnect"); } catch (e) { return toast(String(e)); }
      Object.assign(cloud, { on: false, tag: "", sent: "", at: 0, error: "" }); clearTimeout(cloud.timer); cloudChanged();
    })));
  if (cloud.error) out.push(el("p", { textContent: "Ошибка: " + cloud.error }));
  return out;
}
const current = () => S.queue[S.index];
const isFav = (t) => S.favs.some((f) => f.id === t.id);

// ---------- анимации ----------
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const EASE = "cubic-bezier(.2, .85, .25, 1)";
const animate = (e, frames, duration, easing = EASE) => (calm.matches ? null : e.animate(frames, { duration, easing }));
/** Плавно меняет размытую обложку на фоне. */
let glowUrl = "";
function setGlow(url) {
  if (url === glowUrl) return;
  glowUrl = url;
  const old = [...document.querySelectorAll("#glow canvas")];
  const retire = () => old.forEach((i) => { i.classList.remove("on"); setTimeout(() => i.remove(), 1000); });
  if (!url) return retire();
  const img = new Image();
  img.onload = () => {
    // Пока обложка грузилась, трек мог смениться.
    if (glowUrl !== url) return;
    // Размываем уменьшением и плавным растягиванием: фильтр blur темнит края и тяжёл для телефона.
    let from = img;
    for (const size of [40, 12, 36, 108, 324]) {
      const c = el("canvas", { width: size, height: size }), ctx = c.getContext("2d", { willReadFrequently: true }); // без видеокарты: WebKit теряет такие холсты
      ctx.imageSmoothingQuality = "high";
      ctx.drawImage(from, 0, 0, size, size);
      from = c;
    }
    $("#glow").prepend(from);
    from.offsetWidth; from.classList.add("on"); retire();
  };
  img.onerror = () => { if (glowUrl === url) retire(); };
  img.src = url;
}
function openPlayer() {
  const bar = $("#bar");
  if (bar.classList.contains("full")) return;
  bar.classList.add("full");
  bar.scrollTop = 0;
  drawNext();
  animate(bar, [{ transform: "translateY(100%)", opacity: 0.4 }, { transform: "none", opacity: 1 }], 420);
  animate($("#cover"), [{ transform: "scale(.8)" }, { transform: "none" }], 520);
}
let closing = false;
async function closePlayer() {
  const bar = $("#bar");
  if (closing || !bar.classList.contains("full")) return;
  closing = true;
  await animate(bar, [{ transform: "none", opacity: 1 }, { transform: "translateY(100%)", opacity: 0.4 }], 260, "ease-in")?.finished.catch(() => {});
  bar.classList.remove("full");
  // Свёрнутому плееру панель не нужна: иначе её кнопка осталась бы подсвеченной.
  showPanel("");
  animate(bar, [{ transform: "translateY(24px)", opacity: 0 }, { transform: "none", opacity: 1 }], 260);
  closing = false;
}

// ---------- воспроизведение ----------
/** Множитель громкости по измерению YouTube. Усилить тихие нельзя, поэтому остальные чуть приглушаем до их уровня. */
const HEADROOM = 4;
const gainFor = (db) => (S.level ? 10 ** (Math.max(-20, Math.min(0, -HEADROOM - (db || 0))) / 20) : 1);

/** ПК: играет элемент <audio>, очередь ведём сами. Второй элемент нужен для плавного перехода. */
class WebEngine {
  constructor() {
    this.a = this.make();
    this.old = this.make();
    this.setVolume();
    const ms = navigator.mediaSession;
    if (ms) {
      const on = (k, f) => { try { ms.setActionHandler(k, f); } catch { /* действие не поддерживается */ } };
      on("play", () => this.a.play()); on("pause", () => { this.endFade(); this.a.pause(); });
      on("nexttrack", () => this.step(1)); on("previoustrack", () => this.step(-1));
      on("seekto", (d) => this.seek(d.seekTime));
    }
  }
  make() {
    const a = Object.assign(new Audio(), { crossOrigin: "anonymous" }), mine = (f) => () => { if (a === this.a) f(); };
    a.ontimeupdate = mine(() => { this.report(); this.nearEnd(); });
    a.ondurationchange = a.onplay = a.onpause = a.onplaying = a.onwaiting = a.onseeked = mine(() => this.report());
    a.onended = mine(() => (S.repeat === "one" ? this.start(true) : this.step(1, true)));
    a.onerror = mine(() => { if (a.getAttribute("src")) failed(); });
    return a;
  }
  report() {
    const a = this.a;
    play = {
      playing: !a.paused, waiting: !a.paused && a.readyState < 3, pos: a.currentTime,
      dur: Number.isFinite(a.duration) ? a.duration : current()?.duration || 0,
      real: Number.isFinite(a.duration) ? current()?.id : null,
    };
    drawBar();
  }
  /** Пора ли начинать следующий трек поверх конца этого. */
  nearEnd() {
    const a = this.a, left = a.duration - a.currentTime;
    if (!S.fade || this.fading || a.paused || S.repeat === "one" || !(a.duration > S.fade * 3) || left > S.fade || left < 0.5) return;
    if (S.index + 1 < S.queue.length || S.repeat === "all") this.step(1, true, left);
  }
  /** Прежний трек затихает на втором элементе, новый набирает громкость на первом. */
  beginFade(sec) {
    this.endFade();
    [this.a, this.old] = [this.old, this.a];
    this.fading = { sec, from: this.old.currentTime, timer: setInterval(() => this.setVolume(), 40) };
  }
  endFade() {
    if (!this.fading) return;
    clearInterval(this.fading.timer);
    this.fading = null;
    this.old.pause(); this.old.removeAttribute("src"); this.old.load();
    this.setVolume();
  }
  setVolume() {
    const f = this.fading;
    const loud = (a) => S.volume * gainFor(a.loudness);
    // С эквалайзером WebKit не слушается громкости самого элемента, поэтому регулируем её в цепочке.
    const set = (a, v) => {
      if (!a.out) { a.volume = v; return; }
      a.volume = 1; a.out.gain.value = v;
    };
    if (!f) { set(this.a, loud(this.a)); return; }
    // Новый трек мог начаться позже из-за загрузки, поэтому его громкость растёт по его же времени.
    const part = (x) => Math.min(1, Math.max(0, x / f.sec)) * Math.PI / 2;
    const out = this.old.ended ? f.sec : this.old.currentTime - f.from;
    set(this.old, loud(this.old) * Math.max(0, Math.cos(part(out))));
    set(this.a, loud(this.a) * Math.sin(part(this.a.currentTime)));
    if (out >= f.sec && this.a.currentTime >= f.sec) this.endFade();
  }
  start(autoplay, fade = 0) {
    const t = current();
    if (!t) return;
    if (fade) this.beginFade(fade); else this.endFade();
    const a = this.a;
    a.src = base + t.id; a.loudness = 0;
    this.setVolume();
    invoke("loudness", { id: t.id }).then((db) => {
      if (a.getAttribute("src") === base + t.id) { a.loudness = db; this.setVolume(); }
    }).catch(() => {});
    this.wake();
    if (autoplay) this.a.play().catch(() => {});
    if (navigator.mediaSession && window.MediaMetadata) {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: t.title, artist: t.artist, artwork: t.thumb ? [{ src: t.thumb }] : [],
      });
    }
    changed();
    const next = S.queue[S.index + 1];
    if (autoplay && next) invoke("prepare", { id: next.id }).catch(() => {});
  }
  load(autoplay) { this.start(autoplay); }
  sync() {}
  // При выборе трека вручную переход короткий: ждать никто не хочет.
  jump(i, fade = S.fade && !this.a.paused ? 0.8 : 0) { S.index = i; this.start(true, fade); }
  toggle() {
    this.wake();
    if (!this.a.getAttribute("src") || this.a.error) this.start(true);
    else if (this.a.paused) this.a.play().catch(() => {});
    else { this.endFade(); this.a.pause(); }
  }
  seek(s) { this.endFade(); this.a.currentTime = s; }
  step(d, auto, fade) {
    if (d < 0 && this.a.currentTime > 4) return this.seek(0);
    let i = S.index + d;
    if (i >= S.queue.length) {
      if (S.repeat !== "all") { if (!auto) toast("Это последний трек"); return; }
      i = 0;
    }
    auto ? this.jump(i, fade || 0) : this.jump(Math.max(0, i));
  }
  repeat() {}
  setSound() { this.setVolume(); this.setEq(); }
  /** Цепочка эквалайзера создаётся при первом включении: без неё звук идёт напрямую. */
  setEq() {
    const gains = eqGains();
    if (!this.eq) {
      if (!gains.length || !window.AudioContext) return;
      const ctx = new AudioContext(), pre = ctx.createGain();
      const bands = BANDS.map((hz) => Object.assign(ctx.createBiquadFilter(), { type: "peaking" }));
      bands.forEach((b, i) => { b.frequency.value = BANDS[i]; b.Q.value = 1.41; });
      [pre, ...bands].reduce((a, b) => (a.connect(b), b)).connect(ctx.destination);
      for (const a of [this.a, this.old]) {
        a.out = ctx.createGain();
        ctx.createMediaElementSource(a).connect(a.out).connect(pre);
      }
      this.eq = { ctx, pre, bands };
      this.setVolume();
    }
    const { ctx, pre, bands } = this.eq, soon = ctx.currentTime;
    pre.gain.setTargetAtTime(10 ** (-Math.max(0, ...gains) / 20), soon, 0.03);
    bands.forEach((b, i) => b.gain.setTargetAtTime(gains[i] || 0, soon, 0.03));
    this.wake();
  }
  /** Браузер усыпляет звук, пока пользователь ничего не нажал. */
  wake() { if (this.eq?.ctx.state === "suspended") this.eq.ctx.resume().catch(() => {}); }
}

/** Android: играет системный плеер, он же сам переключает треки в фоне. */
class AndroidEngine {
  constructor() {
    this.lastError = 0;
    this.poll();
    setInterval(() => this.poll(), 500);
  }
  call(command, args = {}) {
    return invoke("native", { command, args }).catch((e) => toast(String(e)));
  }
  items() { return S.queue.map(({ id, title, artist, duration, thumb }) => ({ id, title, artist, duration, thumb, url: base + id })); }
  async poll() {
    const s = await invoke("native", { command: "state", args: {} }).catch(() => null);
    if (!s || !s.count) return;
    // Музыку включили из машины или с кнопки: показываем ту очередь, что играет.
    if (s.foreign && !document.hidden) return this.adopt();
    play = { playing: s.playing, waiting: s.waiting, pos: s.pos / 1000, dur: s.dur > 0 ? s.dur / 1000 : current()?.duration || 0, real: s.dur > 0 ? s.id : null };
    // Номер верен, только если очередь в плеере уже совпадает с нашей.
    if (s.index !== S.index && S.queue[s.index]?.id === s.id) { S.index = s.index; changed(); }
    if (s.errors > this.lastError) failed();
    this.lastError = s.errors;
    drawBar();
  }
  async adopt() {
    const q = await invoke("native", { command: "adopt", args: {} }).catch(() => null);
    if (!q?.items?.length) return;
    heard.broken = true;
    S.queue = q.items; S.index = q.index;
    const preset = WAVES.find(([k]) => k === q.wave);
    Object.assign(S.wave, preset ? { on: true, ...PLAIN_WAVE, ...preset[4] } : { on: false });
    changed();
    draw();
  }
  load(autoplay) { changed(); this.call("load", { items: this.items(), index: S.index, play: autoplay }); this.repeat(); }
  sync() { this.call("sync", { items: this.items(), index: S.index }); }
  jump(i) { S.index = i; changed(); this.call("jump", { index: i }); }
  toggle() { this.call("toggle"); }
  seek(s) { this.call("seek", { pos: Math.round(s * 1000) }); }
  step(d) {
    if (d < 0 && play.pos > 4) return this.seek(0);
    let i = S.index + d;
    if (i >= S.queue.length) { if (S.repeat !== "all") return toast("Это последний трек"); i = 0; }
    this.jump(Math.max(0, i));
  }
  repeat() { this.call("repeat", { mode: S.repeat }); }
  setSound() { this.call("sound", { fade: S.fade, level: S.level, eq: eqGains() }); }
  setVolume() {}
}

let failures = 0;
async function failed() {
  const t = current();
  if (!t) return;
  let msg = "Не удалось воспроизвести трек";
  try { await invoke("prepare", { id: t.id }); } catch (e) { msg = String(e); }
  if (!S.loggedIn && /войти/i.test(msg)) { toast("YouTube требует войти в аккаунт"); return go("settings"); }
  if (heard.t === t) heard.broken = true;
  toast(`${t.title}: ${msg}`);
  // Пропускаем недоступный трек, но не перебираем всю очередь при общей неполадке.
  if (++failures < 3 && current()?.id === t.id && S.queue[S.index + 1]) engine.jump(S.index + 1);
}

/** Вызывается при каждой смене трека. */
function changed() {
  if (heard.t !== current()) checkSwap();
  settle(true);
  save();
  drawBar();
  mark();
  drawNext();
  if (words.on) loadWords();
  extend();
}
/** Сколько трека на самом деле прозвучало: перемотка вперёд не считается. */
let heard = { t: null, sec: 0, pos: 0, at: 0 };
function listen() {
  const now = Date.now(), d = play.pos - heard.pos;
  if (heard.t && heard.t === current() && d > 0 && d < (now - heard.at) / 1000 + 1.5) heard.sec += d;
  heard.pos = play.pos; heard.at = now;
}
/** Подводит итог прошлого трека, если текущий сменился. */
function settle(moved) {
  const old = heard.t, t = current() || null;
  if (old === t) return;
  if (old && !heard.broken) {
    const part = heard.sec / (old.duration || 200);
    // Короткое прослушивание — пропуск, только если перешли дальше, а не включили другое.
    const skipped = moved && part < 0.3 && S.queue[S.index - 1] === old;
    const kind = part >= 0.6 ? "finish" : skipped ? "skip" : heard.sec > 5 ? "none" : null;
    if (kind) Wave.learn(S.stats, old, kind);
    if (kind && moved && S.wave.on && Wave.react(waveSession, old, kind)) setTimeout(() => {
      if (!S.wave.on) return;
      toast("Пробую другое направление"); rebuildWave();
    });
  }
  heard = { t, sec: 0, pos: 0, at: Date.now() };
}

const radios = new Map();
async function radioFor(id, kind = "") {
  const key = id + kind;
  if (!radios.has(key)) {
    if (radios.size > 100) radios.clear();
    radios.set(key, await invoke("radio", { id, kind }));
  }
  return radios.get(key);
}
/** Настроение нынешнего прослушивания: что понравилось и что пропустили прямо сейчас. */
let waveSession = Wave.session();
const waveBatch = (queue) =>
  Wave.build({ favs: S.favs, lists: S.lists, stats: S.stats, banned: S.banned, start: S.wave.start, mode: S.wave.mode,
    mood: S.wave.mood, activity: S.wave.activity, lang: S.wave.lang, around: S.wave.around, session: waveSession, queue }, radioFor, {}, (ids) => invoke("traits", { ids }));

let extending = false, noMoreAfter = null;
/** Продолжает очередь. `scrolled` — до конца списка долистали, ждать конца музыки не нужно. */
async function extend(scrolled) {
  const last = S.queue.at(-1), wave = S.wave.on;
  if (extending || !last || (scrolled ? noMoreAfter === last : S.index < S.queue.length - (wave ? 5 : 2))) return;
  if (!wave && (!S.radio || S.repeat !== "off")) return;
  extending = true;
  document.body.classList.add("extending");
  let stale = false;
  try {
    let more;
    if (wave) {
      const r = await waveBatch(S.queue);
      more = r.tracks; waveSeeds = r.seeds;
    } else {
      const have = new Set(S.queue.map((t) => t.id));
      more = (await invoke("radio", { id: last.id })).filter((t) => !have.has(t.id)).slice(0, 25);
    }
    // Пока ждали ответ, пользователь мог включить другое.
    stale = S.queue.at(-1) !== last || S.wave.on !== wave;
    if (!more.length) noMoreAfter = last;
    if (more.length && !stale) {
      S.queue.push(...more);
      // Волна бесконечна, поэтому давно сыгранное из очереди убираем.
      if (wave && S.index > 60) { S.queue.splice(0, S.index - 30); S.index = 30; }
      queueEdited();
      if (S.tab === "wave") draw();
    }
  } catch { /* не вышло сейчас — попробуем на следующем треке */ }
  extending = false;
  document.body.classList.remove("extending");
  if (stale) extend();
}
/** Подгружает очередь, когда до конца списка остаётся меньше экрана. */
function nearListEnd(e) {
  const l = e.currentTarget, page = S.pages.at(-1);
  if (l.id === "view" && page?.data?.next && l.scrollHeight - l.scrollTop - l.clientHeight < l.clientHeight * 1.5) return loadMore(page);
  if (l.id === "view" && (S.tab !== "queue" || S.pages.length)) return;
  if (l.scrollHeight - l.scrollTop - l.clientHeight < l.clientHeight) extend(true);
}

let waveSeeds = [], waveBusy = false, waveNo = 0;
/** `around` — волна по треку или исполнителю: { name, tracks }; null — обычная. */
async function startWave(around) {
  if (around !== undefined) {
    Object.assign(S.wave, { on: false, ...PLAIN_WAVE, around });
    cards.pos = wheel.pos = null;
    go("wave");
  }
  // Пока волна подбирается, можно выбрать другую: важен только последний выбор.
  const no = ++waveNo;
  waveSession = Wave.session();
  waveBusy = true; draw();
  try {
    const { tracks, seeds } = await waveBatch([]);
    if (no !== waveNo) return;
    if (tracks.length) {
      waveSeeds = seeds; S.repeat = "off";
      playList(tracks, 0);
      S.wave.on = true; save(); extend();
    } else toast(hasTaste() ? "Ничего нового не нашлось. Попробуйте другое настроение." : "Сначала выберите, с чего начать");
  } catch (e) { if (no !== waveNo) return; toast(String(e)); }
  waveBusy = false; draw();
}
const hasTaste = () => S.wave.around || S.wave.start.length || S.favs.length || S.lists.some((l) => l.tracks.length)
  || Object.values(S.stats).some((s) => s.score > 0);
/** Подбирает продолжение заново, не трогая то, что играет. */
function rebuildWave() {
  if (!S.wave.on) return;
  S.queue.length = S.index + 1;
  queueEdited(); extend();
}
const isBanned = (t) => S.banned.tracks.some((b) => b.id === t.id);
/** Дизлайк: трек больше не появится, исполнитель станет редким, очередь подбирается заново. */
async function dislike(t, artist) {
  if (artist) S.banned.artists.push(Wave.artistKey(t));
  else if (!isBanned(t)) S.banned.tracks.push(t);
  S.favs = S.favs.filter((f) => f.id !== t.id);
  if (S.stats[t.id]) S.stats[t.id].score = Math.min(0, S.stats[t.id].score);
  toast(artist ? "Исполнитель скрыт из волны" : "Больше не поставлю в волну");
  save();
  const playing = current(), hit = playing && (playing.id === t.id || (artist && Wave.artistKey(playing) === Wave.artistKey(t)));
  if (!S.wave.on) { if (hit && S.queue[S.index + 1]) engine.step(1); drawBar(); return; }
  Wave.react(waveSession, t, "dislike");
  // Оценка уже учтена, второй раз как пропуск не считаем.
  if (hit) heard.broken = true;
  S.queue.length = S.index + 1;
  queueEdited();
  await extend();
  if (hit && current() === playing && S.queue[S.index + 1]) engine.step(1);
}
function queueEdited() {
  engine.sync();
  save();
  drawNext();
  if (S.tab === "queue") draw();
}
function playList(tracks, i, single) {
  failures = 0;
  settle(false);
  S.wave.on = false;
  S.queue = single ? [tracks[i]] : [...tracks];
  S.index = single ? 0 : i;
  engine.load(true);
}

// ---------- экран ----------
function go(tab) {
  S.tab = tab; S.list = null; S.pages = [];
  $("#bar").classList.remove("full");
  draw();
}
function trackRow(t, i, tracks, opts = {}) {
  const row = el("div", { className: "track" });
  row.dataset.id = t.id;
  if (opts.queue) row.dataset.i = i;
  row.append(
    el("button", { className: "now", onclick: () => (opts.queue ? (failures = 0, engine.jump(i)) : playList(tracks, i, opts.single)) },
      el("img", { src: t.thumb || "", alt: "", loading: "lazy" }),
      el("span", { className: "meta" }, el("b", { textContent: t.title }), el("i", {}, t.explicit ? el("span", { className: "e", textContent: "E", title: "Без цензуры" }) : null, t.artist)),
      icon("download"), el("span", { className: "len", textContent: t.duration ? time(t.duration) : "" })),
    el("button", { title: "Действия", onclick: () => menu(t, i, opts) }, icon("more")));
  return row;
}
function mark() {
  const saved = new Set(S.saved.map((t) => t.id));
  for (const r of document.querySelectorAll(".track[data-id]")) {
    r.classList.toggle("saved", saved.has(r.dataset.id));
    r.classList.toggle("saving", saving.has(r.dataset.id));
    r.classList.toggle("on", r.dataset.i != null ? +r.dataset.i === S.index : r.dataset.id === current()?.id);
  }
}
const rows = (tracks, opts) => tracks.map((t, i) => trackRow(t, i, tracks, opts));
const button = (text, onclick, main) => el("button", { className: "btn" + (main ? " main" : ""), textContent: text, onclick });
const shuffled = (a) => {
  a = [...a];
  for (let i = a.length - 1; i > 0; i--) { const j = Math.floor(Math.random() * (i + 1)); [a[i], a[j]] = [a[j], a[i]]; }
  return a;
};
const listButtons = (tracks) => tracks.length
  ? [button("Слушать", () => playList(tracks, 0), true), button("Перемешать", () => playList(shuffled(tracks), 0)),
    tracks.some((t) => !isSaved(t)) ? button("Скачать все", () => saveTracks(tracks)) : null].filter(Boolean) : [];

// ---------- скачивание ----------
const saving = new Set();
const isSaved = (t) => S.saved.some((x) => x.id === t.id);
let savingNow = false;
const saveQueue = [];
/** Качаем по одному треку: на частые запросы YouTube отвечает отказом. */
async function saveTracks(tracks) {
  const fresh = tracks.filter((t) => !isSaved(t) && !saving.has(t.id));
  if (!fresh.length) return;
  fresh.forEach((t) => saving.add(t.id));
  saveQueue.push(...fresh);
  toast(fresh.length > 1 ? `Скачиваю треков: ${fresh.length}` : "Скачиваю…");
  savedChanged();
  if (savingNow) return;
  savingNow = true;
  let done = 0, failed = 0, folder = "", reason = "";
  while (saveQueue.length) {
    const t = saveQueue.shift();
    try {
      folder = await invoke("download", { track: t });
      S.saved.unshift(t); done++;
    } catch (e) { failed++; reason = String(e); }
    saving.delete(t.id);
    savedChanged();
  }
  savingNow = false;
  const where = isAndroid ? "«Прочее» → «Скачанное»" : folder;
  toast(failed ? `Скачано: ${done}, не вышло: ${failed}. ${reason}` : done > 1 ? `Скачано треков: ${done}. ${where}` : `Скачано. ${where}`);
}
function savedChanged() {
  mark(); drawBar();
  if (S.tab === "saved" && !S.pages.length) draw();
}
async function removeSaved(t) {
  try { await invoke("remove_download", { id: t.id }); } catch (e) { return toast(String(e)); }
  S.saved = S.saved.filter((x) => x.id !== t.id);
  savedChanged(); toast("Файл удалён");
}

// ---------- исполнители и альбомы ----------
const pageCache = new Map();
async function openPage(id, title) {
  closePlayer();
  if (S.pages.at(-1)?.id === id) return;
  const p = { id, title, data: pageCache.get(id) };
  S.pages.push(p); draw();
  if (p.data) return;
  try {
    p.data = await invoke("browse", { id });
    if (pageCache.size > 40) pageCache.clear();
    pageCache.set(id, p.data);
  } catch (e) { p.error = String(e); }
  if (S.pages.at(-1) === p) { draw(); appear($("#view")); }
}
/** Догружает длинный плейлист: YouTube отдаёт по 100 песен. */
async function loadMore(p) {
  const d = p.data;
  if (!d?.next || p.loading) return false;
  p.loading = true;
  try {
    const part = await invoke("browse_more", { token: d.next }), have = new Set(d.tracks.map((t) => t.id)), at = d.tracks.length;
    const fresh = part.tracks.filter((t) => !have.has(t.id));
    d.tracks.push(...fresh);
    d.next = part.tracks.length ? part.next : null;
    if (S.pages.at(-1) === p && $("#page-rows")) {
      $("#page-rows").append(...fresh.map((t, i) => trackRow(t, at + i, d.tracks, {})));
      if (!d.next) $("#page-more")?.remove();
      mark();
    }
  } catch (e) { toast(String(e)); p.loading = false; return false; }
  p.loading = false;
  return true;
}
/** Копирует плейлист или альбом в «Мои плейлисты» целиком. */
async function keepPage(p) {
  if (p.data.next) toast("Загружаю плейлист целиком…");
  while (p.data.next && p.data.tracks.length < 1000) if (!(await loadMore(p))) break;
  const name = p.data.title || p.title, tracks = [...p.data.tracks];
  S.lists.push({ id: String(Date.now()), name, tracks });
  save();
  toast(`«${name}» сохранён в «Плейлисты», треков: ${tracks.length}`);
}
async function openArtist(t) {
  const list = t.artists || [];
  if (list.length === 1) return openPage(list[0].id, list[0].name);
  if (list.length > 1) return choose("Исполнитель", list.map((a) => [a.name, () => openPage(a.id, a.name)]));
  // У старых записей ссылки нет: ищем исполнителя по имени.
  try {
    const [a] = await invoke("search_artists", { query: Wave.artistKey(t) || t.artist });
    a ? openPage(a.id, a.title) : toast("Исполнитель не найден");
  } catch (e) { toast(String(e)); }
}
const tile = (c) => el("button", { className: "tile" + (c.round ? " round" : ""), onclick: () => openPage(c.id, c.title) },
  el("img", { src: c.thumb || "", alt: "", loading: "lazy" }), el("b", { textContent: c.title }), el("i", { textContent: c.subtitle }));
function pageView(p) {
  const d = p.data;
  if (!d) return [el("h1", { textContent: p.title }), el("p", { textContent: p.error || "Загружаю…" }),
    p.error ? button("Повторить", () => { S.pages.pop(); openPage(p.id, p.title); }) : null].filter(Boolean);
  const out = [el("div", { className: "hero" + (d.round ? " round" : "") },
    el("img", { src: d.thumb || "", alt: "" }), el("h1", { textContent: d.title || p.title }), el("p", { textContent: d.subtitle }),
    d.artists.length ? el("div", { className: "row" }, ...d.artists.map((a) => el("button", { className: "chip", textContent: a.name, onclick: () => openPage(a.id, a.name) }))) : null),
    el("div", { className: "row" }, ...listButtons(d.tracks),
      d.round && d.tracks.length ? button("Волна", () => startWave({ name: d.title, tracks: d.tracks.slice(0, 6) })) : null,
      !d.round && d.tracks.length ? button("Сохранить к себе", () => keepPage(p)) : null),
    el("div", { id: "page-rows" }, ...rows(d.tracks, {})), d.next ? el("p", { id: "page-more", textContent: "Загружаю дальше…" }) : null].filter(Boolean);
  if (d.all) out.push(button("Все треки", () => openPage(d.all, d.title)));
  for (const s of d.sections) out.push(el("h2", { textContent: s.title }), el("div", { className: "tiles" }, ...s.cards.map(tile)));
  return out;
}

/** «Память»: сколько места отдано прослушанному. */
function cacheView() {
  const note = el("p", { textContent: "Считаю…" }), size = (b) => (b >= 1e9 ? (b / 1e9).toFixed(1).replace(".", ",") + " ГБ" : Math.round(b / 1e6) + " МБ");
  const show = (i) => {
    note.textContent = !S.cacheMb ? "Прослушанное не сохраняется: каждый раз песня загружается заново."
      : i.tracks ? `Сейчас занято ${size(i.bytes)}, песен: ${i.tracks}.` : "Пока пусто: песни сохранятся, когда вы их послушаете.";
  };
  const fail = (e) => { note.textContent = String(e); };
  invoke("cache_info").then(show).catch(fail);
  const chips = [[0, "Не хранить"], [500, "500 МБ"], [1000, "1 ГБ"], [3000, "3 ГБ"], [10000, "10 ГБ"]].map(([mb, textContent]) => Object.assign(el("button", {
    className: "chip" + (S.cacheMb === mb ? " on" : ""), textContent, onclick: () => {
      S.cacheMb = mb; save();
      chips.forEach((c) => c.classList.toggle("on", c.mb === mb));
      invoke("set_cache", { mb }).then(show).catch(fail);
    } }), { mb }));
  return [el("h1", { textContent: "Память" }),
    el("p", { textContent: "Прослушанные песни остаются на устройстве: повтор включается сразу, без трафика и даже без интернета. Когда место кончится, удалятся те, что вы давно не слушали." }),
    el("div", { className: "row", id: "cache" }, ...chips), note,
    el("div", { className: "row" }, button("Очистить", () => invoke("clear_cache").then((i) => { show(i); toast("Память очищена"); }).catch(fail)))];
}
/** Показывает, что выравнивание действительно работает. */
function loudnessNote(t) {
  const p = el("p", { textContent: "" });
  invoke("loudness", { id: t.id }).then((db) => {
    p.textContent = db == null ? "YouTube не сообщил громкость этого трека"
      : `Сейчас играет: ${Math.abs(db) < 0.5 ? "обычная громкость" : `на ${Math.abs(db).toFixed(1)} дБ ${db > 0 ? "громче" : "тише"} обычного`}`;
  }).catch(() => {});
  return p;
}
/** Разделы вкладки «Прочее». */
const MORE = {
  favs: ["Избранное", "heart", () => `Треков: ${S.favs.length}`],
  lists: ["Плейлисты", "list", () => `Плейлистов: ${S.lists.length}`],
  saved: ["Скачанное", "download", () => `Треков: ${S.saved.length}`],
  eq: ["Эквалайзер", "eq", () => (S.eq.on ? PRESETS[S.eq.preset]?.[0] || "Свой" : "Выключен")],
  queue: ["Очередь", "queue", () => `Треков: ${S.queue.length}`],
  settings: ["Аккаунт", "user", () => (upd.found ? "Есть обновление" : S.loggedIn ? "Вход выполнен" : "Войти в YouTube")],
};
/** Шаг назад: страница исполнителя → раздел → «Прочее» → «Волна». С «Волны» возвращает false, и на Android приложение сворачивается. */
function goBack() {
  if (tune.open) tune.close();
  else if (dialog.open) dialog.close();
  else if ($("#bar").classList.contains("full")) closePlayer();
  else if (S.pages.length) { S.pages.pop(); draw(); }
  else if (S.list) { S.list = null; draw(); }
  else if (MORE[S.tab]) go("more");
  else if (S.tab !== "wave") go("wave");
  else return false;
  return true;
}
/** Окно «Настроить волну»: [значение, подпись, рисунок или цвет]. Одно и то же нажатие выбирает и снимает выбор. */
const TUNE = {
  activity: ["Под занятие", [["wake", "Просыпаюсь"], ["road", "В дороге"], ["focus", "Работаю"], ["workout", "Тренируюсь"], ["party", "Отдыхаю с друзьями"], ["sleep", "Засыпаю"]]],
  mode: ["По характеру", [["known", "Любимое", "heart", "red"], ["new", "Незнакомое", "new", "gold"], ["popular", "Популярное", "popular", "teal"]]],
  mood: ["Под настроение", [["energy", "Бодрое", "#ffb03a", "#f2541a"], ["happy", "Весёлое", "#f3f04a", "#5fc92c"], ["calm", "Спокойное", "#3fe6c0", "#1c9fd0"], ["sad", "Грустное", "#3f8cff", "#5a1fe0"], ["romance", "Романтика", "#ff9fc0", "#d0226e"]]],
  lang: ["По языку", [["ru", "Русский"], ["other", "Иностранный"], ["none", "Без слов"]]],
};
/** Настройки волны одним нажатием: [ключ, подпись, иконка, цвет, что меняется]. */
const WAVES = [
  ["mix", "Моя волна", "wave", "lilac", {}],
  ["energy", "Бодрое", "energy", "gold", { mood: "energy" }],
  ["calm", "Спокойное", "calm", "teal", { mood: "calm" }],
  ["known", "Переслушать любимое", "heart", "red", { mode: "known" }],
  ["happy", "Весёлое", "happy", "gold", { mood: "happy" }],
  ["sad", "Грустное", "sad", "blue", { mood: "sad" }],
  ["party", "Вечеринка", "party", "pink", { activity: "party" }],
  ["new", "Незнакомое", "new", "lilac", { mode: "new" }],
  ["road", "В дороге", "road", "blue", { activity: "road" }],
  ["workout", "Тренировка", "workout", "gold", { activity: "workout" }],
  ["romance", "Романтика", "romance", "pink", { mood: "romance" }],
  ["popular", "Популярное", "popular", "red", { mode: "popular" }],
  ["focus", "Для работы", "focus", "teal", { activity: "focus" }],
  ["sleep", "Для сна", "sleep", "night", { activity: "sleep" }],
];
const PLAIN_WAVE = { mode: "mix", mood: "", activity: "", around: null };
function setWave(patch) {
  Object.assign(S.wave, { on: false, ...PLAIN_WAVE, ...patch });
  save(); startWave();
}
/** Выбранные настройки словами: «Работаю · Спокойное · Русский». */
const tuneNote = (w = S.wave) => Object.entries(TUNE).map(([k, [, list]]) => list.find(([v]) => v === w[k])?.[1]).filter(Boolean).join(" · ");

const tune = $("#tune");
tune.onclick = (e) => { if (e.target === tune) tune.close(); };
function openTune() {
  const start = JSON.stringify(S.wave), pick = { mode: S.wave.mode, mood: S.wave.mood, activity: S.wave.activity, lang: S.wave.lang };
  let play = false;
  const box = el("div", { className: "tune" });
  const show = () => {
    const button = (field, v, name, look, tone) => {
      const b = el("button", { className: pick[field] === v ? "on" : "", onclick: () => { pick[field] = pick[field] === v ? (field === "mode" ? "mix" : "") : v; show(); } });
      b.setAttribute("aria-pressed", pick[field] === v);
      if (field === "mode") { const p = icon("x"); p.firstChild.setAttribute("href", "#w-" + look); p.style.fill = `url(#g-${tone})`; p.style.setProperty("--glow", GLOWS[tone]); b.append(p); }
      if (field === "mood") b.append(el("span", { style: `background:linear-gradient(170deg, ${look}, ${tone}); --glow:${tone}` }));
      b.append(name);
      return b;
    };
    const top = box.querySelector(".body")?.scrollTop || 0;
    box.replaceChildren(
      el("header", {}, el("h1", { textContent: "Настроить волну" }),
        el("button", { title: "Сбросить", onclick: () => { Object.assign(pick, { mode: "mix", mood: "", activity: "", lang: "" }); show(); } }, icon("reset")),
        el("button", { title: "Закрыть", onclick: () => tune.close() }, icon("close"))),
      el("div", { className: "body" }, ...Object.entries(TUNE).flatMap(([field, [title, list]]) => [el("h3", { textContent: title }), el("div", { className: "opts " + field }, ...list.map((o) => button(field, ...o)))])),
      el("button", { className: "btn main", textContent: "Слушать", onclick: () => { play = true; tune.close(); } }));
    box.querySelector(".body").scrollTop = top;
  };
  show();
  tune.replaceChildren(box);
  tune.onclose = () => {
    Object.assign(S.wave, pick);
    const changed = JSON.stringify(S.wave) !== start;
    if (changed) { S.wave.around = null; save(); }
    if (play) return setWave({ mode: pick.mode, mood: pick.mood, activity: pick.activity });
    // Закрыли без «Слушать»: играющая песня остаётся, меняется только то, что будет после неё.
    if (changed && S.wave.on) { waveSession = Wave.session(); rebuildWave(); toast(tuneNote() ? "Дальше: " + tuneNote() : "Настройки волны сброшены"); }
    draw();
  };
  tune.showModal();
}
/** Любимые исполнители с парой песен, от которых пойдёт волна. */
function topArtists(count) {
  const liking = Wave.affinity({ stats: S.stats, favs: S.favs, banned: S.banned }), songs = new Map();
  const add = (t) => {
    const k = Wave.artistKey(t);
    if (!k || S.banned.artists.includes(k)) return;
    if (!songs.has(k)) songs.set(k, []);
    if (songs.get(k).length < 6 && !songs.get(k).some((x) => x.id === t.id)) songs.get(k).push(t);
  };
  S.favs.forEach(add);
  Object.values(S.stats).filter((s) => s.score > 0).sort((a, b) => b.score - a.score).forEach((s) => add(s.t));
  return [...songs].filter(([k]) => liking.get(k) > 0.5).sort(([a], [b]) => liking.get(b) - liking.get(a)).slice(0, count)
    .map(([, tracks]) => ({ name: tracks[0].artists?.[0]?.name || tracks[0].artist.split(/,| и | & | feat/i)[0].trim(), tracks }));
}
const narrow = matchMedia("(max-width: 900px)");
const waveName = () => S.wave.around?.name || WAVES.find(([k]) => k === waveKey())?.[1] || "Моя волна";
narrow.addEventListener("change", () => { cards.pos = wheel.pos = null; if (S.tab === "wave") draw(); });
const waveNote = () => (waveBusy ? "Подбираю музыку…"
  : waveKey() === "tune" || (S.wave.lang && !S.wave.around) ? tuneNote()
  : S.wave.on && current() && waveSeeds.length ? "На основе: " + [...new Set(waveSeeds.map((t) => t.artist))].join(", ")
  : hasTaste() ? "Бесконечная музыка по вашему вкусу" : "Выберите, с чего начать, дальше волна подстроится сама");
/** Обновляет открытый экран волны на месте, чтобы не обрывать прокрутку. */
function refreshWave() {
  const page = $(".wave-page");
  if (!page || !picker().refresh()) return false;
  const on = S.wave.on && current(), b = $("#wave-play");
  page.querySelector("h1").textContent = waveName();
  page.querySelector("p").textContent = waveNote();
  b.classList.toggle("busy", waveBusy);
  b.title = on ? "Играть или пауза" : "Включить волну";
  b.onclick = () => (S.wave.on && current() ? engine.toggle() : startWave());
  $("#wave").classList.toggle("live", !!on && play.playing);
  $("#wave-play use").setAttribute("href", on && play.playing ? "#i-pause" : "#i-play");
  return true;
}
const waveKey = () => {
  if (S.wave.around) return "a:" + S.wave.around.name;
  const same = WAVES.find(([, , , , patch]) => ["mode", "mood", "activity"].every((k) => S.wave[k] === (patch[k] ?? PLAIN_WAVE[k])));
  return same ? same[0] : "tune";
};

/** Цвета карточек на телефоне: верх и низ. */
const PAIRS = { mix: ["#c4a2ff", "#6433e8"], energy: ["#ffd45e", "#f2641a"], calm: ["#6fe9d6", "#0b7f94"], known: ["#ff8f94", "#cf1650"], sad: ["#83b8ff", "#2743cf"],
  party: ["#ff7be3", "#7420d8"], new: ["#8fdcff", "#5a37ee"], workout: ["#ff9d62", "#d32a22"], romance: ["#ffa9c4", "#b41b72"], happy: ["#ffe866", "#6fbf24"], popular: ["#ffb35c", "#d4204a"], road: ["#7fc8ff", "#1f5fd8"], focus: ["#93e88f", "#0c7f63"], sleep: ["#8577ff", "#1b1360"] };
const GLOWS = { lilac: "#a87dff", pink: "#f0469f", blue: "#4b7dff", teal: "#20bfa9", gold: "#ff9d3c", red: "#ff4f64", night: "#5a3fd6" };
let waveArtists = [];
/** Всё, что можно выбрать для волны. */
function waveItems() {
  const list = WAVES.map(([key, text, shape, color, patch]) => ({ key, text, shape, color, run: () => setWave(patch) }));
  waveArtists.forEach((a, i) => list.splice(3 + i * 5, 0, { key: "a:" + a.name, text: a.name, note: "Исполнитель", img: a.tracks[0].thumb, run: () => setWave({ around: a }) }));
  const own = S.wave.around;
  if (own && !list.some((x) => x.key === waveKey())) list.splice(1, 0, { key: waveKey(), text: own.name, note: "Ваш выбор", img: own.tracks[0].thumb, run: () => setWave({ around: own }) });
  list.push({ key: "shake", plain: true, text: "Встряхнуть волну", shape: "shake", color: "lilac", run: () => {
    radios.clear();
    const { mode, mood, activity, around } = S.wave;
    setWave({ mode, mood, activity, around });
  } });
  list.splice(1, 0, { key: "tune", plain: true, text: "Настроить волну", shape: "tune", color: "lilac", run: openTune });
  return list;
}
function waveButton(x, onclick) {
  const pic = x.shape ? icon("x") : el("img", { src: x.img || "", alt: "", draggable: false });
  if (x.shape) { pic.firstChild.setAttribute("href", "#w-" + x.shape); pic.style.fill = `url(#g-${x.color})`; pic.style.setProperty("--glow", GLOWS[x.color]); }
  const b = el("button", { className: (x.key === waveKey() ? "on" : "") + (x.plain ? " plain" : ""), onclick }, pic,
    el("span", {}, x.note ? el("i", { textContent: x.note }) : null, el("b", { textContent: x.text })));
  b.dataset.key = x.key;
  return b;
}
/** Общее для обоих видов: состав и выделение. */
const waveRow = {
  box: null, pos: null, goal: null,
  sign: (list) => list.map((x) => x.key + x.text + (x.note || "")).join("|"),
  /** Обновляет выделение на месте. Возвращает false, если состав изменился и ряд надо собрать заново. */
  refresh() {
    if (!this.box?.isConnected || this.sig !== this.sign(waveItems())) return false;
    for (const b of this.box.children) b.classList.toggle("on", b.dataset.key === waveKey());
    return true;
  },
};

/**
 * Телефон: карточки по кругу. Обычной прокрутки здесь нет: положение `pos` (номер карточки в середине, дробный)
 * ведёт палец, а после броска — пружина с затуханием. Каждый кадр двигаются только видимые карточки.
 */
const cards = { ...waveRow, STIFF: 5.6,
  build(fresh) {
    if (fresh) waveArtists = topArtists(4);
    const list = waveItems(), kept = this.box && this.pos !== null ? this.box.children[this.near()]?.dataset.key : null, rest = this.pos === null ? 0 : this.pos - Math.round(this.pos);
    cancelAnimationFrame(this.frame);
    this.glide = null;
    this.count = list.length;
    this.sig = this.sign(list);
    this.box = el("div", { id: "wheel", className: "flat" });
    list.forEach((x, i) => {
      const b = waveButton(x, () => { if (!x.plain) { this.goal = x.key; this.go(i); } x.run(); }), [top, low] = PAIRS[x.key] || PAIRS.mix;
      b.style.setProperty("--top", top); b.style.setProperty("--low", low);
      // Крупный бледный повтор иконки в углу карточки придаёт ей глубину.
      if (x.shape && !x.plain) { const back = b.firstChild.cloneNode(true); back.classList.add("back"); b.prepend(el("span", { className: "deco" }, back)); }
      if (x.img) b.classList.add("photo");
      this.box.append(b);
    });
    // Состав мог измениться: оставляем в середине ту же карточку, что и была.
    const same = list.findIndex((x) => x.key === kept);
    if (this.pos !== null) this.pos = same < 0 ? null : same + rest;
    this.listen();
    return this.box;
  },
  near() { return ((Math.round(this.pos) % this.count) + this.count) % this.count; },
  mount() {
    this.item = this.box.firstChild.offsetWidth;
    this.width = this.box.clientWidth;
    const keys = [...this.box.children].map((b) => b.dataset.key);
    if (this.pos === null) this.pos = Math.max(0, keys.indexOf(waveKey()));
    this.render();
    if (this.goal) { const i = keys.indexOf(this.goal); this.goal = null; if (i >= 0) this.go(i); }
  },
  /** Расставляет карточки по пологой дуге вокруг середины. */
  render() {
    const n = this.count, half = this.width / 2, reach = half / this.item + 1.6;
    for (let i = 0; i < n; i++) {
      let d = (i - this.pos) % n;
      if (d > n / 2) d -= n; else if (d < -n / 2) d += n;
      const b = this.box.children[i], seen = Math.abs(d) < reach;
      if (b.seen !== seen) { b.seen = seen; b.style.visibility = seen ? "" : "hidden"; }
      if (!seen) continue;
      const x = d * this.item, k = x / half, size = 1.05 - 0.09 * Math.min(1, Math.abs(d));
      b.style.transform = `translate3d(${x.toFixed(2)}px, ${(17 * k * k).toFixed(2)}px, 0) rotate(${(4.5 * k).toFixed(3)}deg) scale(${size.toFixed(4)})`;
    }
  },
  /** Плавно доводит до `to`, подхватывая нынешнюю скорость. */
  spring(to, speed = this.speed(), stiff = this.STIFF) {
    if (calm.matches) { this.pos = to; this.render(); return; }
    const from = this.pos - to;
    this.glide = { to, a: from, b: speed + stiff * from, stiff, since: performance.now() };
    cancelAnimationFrame(this.frame);
    const step = (now) => {
      const g = this.glide;
      if (!g || !this.box.isConnected) return;
      const t = Math.max(0, now - g.since) / 1000, fade = Math.exp(-g.stiff * t), left = (g.a + g.b * t) * fade;
      this.pos = g.to + left;
      if (Math.abs(left) < 0.0008 && t > 0.1) { this.pos = this.wrap(g.to); this.glide = null; }
      this.render();
      if (this.glide) this.frame = requestAnimationFrame(step);
    };
    this.frame = requestAnimationFrame(step);
  },
  wrap(p) { return ((p % this.count) + this.count) % this.count; },
  /** Нынешняя скорость пружины, карточек в секунду. */
  speed() {
    const g = this.glide;
    if (!g) return 0;
    const t = (performance.now() - g.since) / 1000;
    return (g.b - g.stiff * (g.a + g.b * t)) * Math.exp(-g.stiff * t);
  },
  /** Едет к карточке `i` кратчайшим путём. */
  go(i) {
    const base = this.glide ? this.glide.to : this.pos;
    let d = (i - this.pos) % this.count;
    if (d > this.count / 2) d -= this.count; else if (d < -this.count / 2) d += this.count;
    if (Math.abs(this.pos + d - base) > 0.001 || !this.glide) this.spring(this.pos + d, this.speed(), 8);
  },
  listen() {
    const box = this.box;
    let touch = null, dragged = false;
    box.addEventListener("pointerdown", (e) => {
      if (e.button || touch) return;
      // Коснулись на ходу: ряд сразу останавливается под пальцем.
      dragged = !!this.glide && Math.abs(this.speed()) > 0.6;
      this.glide = null; cancelAnimationFrame(this.frame);
      touch = { id: e.pointerId, x: e.clientX, pos: this.pos, moved: false, trail: [[e.timeStamp, e.clientX]] };
    });
    box.addEventListener("pointermove", (e) => {
      if (e.pointerId !== touch?.id) return;
      const dx = e.clientX - touch.x;
      if (!touch.moved) {
        if (Math.abs(dx) < 6) return;
        touch.moved = dragged = true;
        // Отсчёт с этого места, чтобы ряд не прыгал на порог.
        touch.x = e.clientX; touch.pos = this.pos;
        try { box.setPointerCapture(e.pointerId); } catch { /* палец уже подняли */ }
        return;
      }
      touch.trail.push([e.timeStamp, e.clientX]);
      while (touch.trail.length > 2 && e.timeStamp - touch.trail[0][0] > 90) touch.trail.shift();
      this.pos = touch.pos - dx / this.item;
      if (!touch.frame) touch.frame = requestAnimationFrame(() => { if (touch) touch.frame = 0; this.render(); });
    });
    const end = (e) => {
      if (e.pointerId !== touch?.id) return;
      const [t0, x0] = touch.trail[0], [t1, x1] = touch.trail.at(-1), still = e.timeStamp - t1 > 90;
      const speed = !touch.moved || still || t1 - t0 < 8 ? 0 : -(x1 - x0) / this.item / ((t1 - t0) / 1000);
      touch = null;
      // Куда докатится ряд с такой скоростью; встаём ровно на карточку.
      const far = Math.max(-this.count * 0.45, Math.min(this.count * 0.45, (speed * 2) / this.STIFF));
      let to = Math.round(this.pos + far);
      if (Math.abs(speed) > 1.2 && to === Math.round(this.pos) && Math.sign(to - this.pos) !== Math.sign(speed)) to += Math.sign(speed);
      this.spring(to, speed);
    };
    box.addEventListener("pointerup", end);
    box.addEventListener("pointercancel", end);
    // После перетаскивания отпускание пальца не должно выбирать карточку.
    box.addEventListener("click", (e) => { if (dragged) { e.preventDefault(); e.stopPropagation(); dragged = false; } }, true);
    box.addEventListener("wheel", (e) => {
      e.preventDefault();
      const d = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY, to = (this.glide ? this.glide.to : this.pos) + d / this.item;
      this.spring(to);
      clearTimeout(this.idle);
      this.idle = setTimeout(() => this.spring(Math.round(this.glide ? this.glide.to : this.pos)), 140);
    }, { passive: false });
    box.addEventListener("keydown", (e) => {
      const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (d) { e.preventDefault(); e.stopPropagation(); this.spring(Math.round(this.glide ? this.glide.to : this.pos) + d); }
    });
  },
};

/** ПК: вертикальная дуга с обычной прокруткой. Крутится по кругу: список повторён несколько раз. */
const wheel = { ...waveRow, COPIES: 5, idle: 0,
  build(fresh) {
    if (fresh) waveArtists = topArtists(4);
    const list = waveItems();
    this.count = list.length;
    this.sig = this.sign(list);
    this.box = el("div", { id: "wheel", onscroll: () => this.scrolled() });
    for (let c = 0; c < this.COPIES; c++) for (const x of list) {
      const b = waveButton(x, (e) => {
        if (!x.plain) { this.goal = { key: x.key, copy: c }; this.center([...this.box.children].indexOf(e.currentTarget)); }
        x.run();
      });
      if (c !== Math.floor(this.COPIES / 2)) { b.tabIndex = -1; b.setAttribute("aria-hidden", "true"); }
      this.box.append(b);
    }
    return this.box;
  },
  center(i) { this.box.scrollTo({ top: (i + 0.5) * (this.period / this.count) - this.box.clientHeight / 2, behavior: calm.matches ? "instant" : "smooth" }); },
  /** После вставки на экран: возвращает прокрутку на место. */
  mount() {
    const item = this.box.firstChild.offsetHeight, half = Math.floor(this.COPIES / 2);
    this.period = item * this.count;
    if (this.pos === null) {
      const at = Math.max(0, [...this.box.children].slice(0, this.count).findIndex((b) => b.classList.contains("on")));
      this.pos = half * this.period + (at + 0.5) * item - this.box.clientHeight / 2;
    }
    this.box.scrollTop = this.pos;
    this.bend();
    if (!this.goal) return;
    // Выбранное плавно встаёт в середину; экран за это время может перерисоваться, поэтому цель помним.
    const i = [...this.box.children].findIndex((b, k) => Math.floor(k / this.count) === this.goal.copy && b.dataset.key === this.goal.key);
    if (i < 0) { this.goal = null; return; }
    this.center(i);
  },
  scrolled() {
    if (!this.box.isConnected) return;
    this.pos = this.box.scrollTop;
    cancelAnimationFrame(this.frame);
    this.frame = requestAnimationFrame(() => this.bend());
    clearTimeout(this.idle);
    // Когда остановились, незаметно возвращаемся к средней копии, чтобы круг не кончался.
    this.idle = setTimeout(() => {
      this.goal = null;
      if (!this.box.isConnected) return;
      const half = Math.floor(this.COPIES / 2), turns = Math.round(this.pos / this.period - half - 0.5 + this.box.clientHeight / 2 / this.period);
      if (turns) this.box.scrollTop = this.pos -= turns * this.period;
    }, 180);
  },
  /** Выгибает список: середина слева, края уходят вправо и гаснут. */
  bend() {
    const h = this.box.clientHeight, item = this.period / this.count, at = this.box.scrollTop, mid = at + h / 2;
    const reach = Math.min(110, this.box.clientWidth * 0.24), first = Math.floor(at / item) - 1, last = Math.ceil((at + h) / item) + 1;
    for (let i = Math.max(0, first); i <= Math.min(this.box.children.length - 1, last); i++) {
      const k = Math.min(1, Math.abs((i + 0.5) * item - mid) / (h / 2)), b = this.box.children[i];
      b.style.transform = `translateX(${(1 - Math.sqrt(1 - k * k * 0.96)) * reach}px)`;
      b.style.opacity = 1 - 0.92 * k ** 2.4;
    }
  },
};
const picker = () => (narrow.matches ? cards : wheel);
addEventListener("resize", () => { if ($("#wheel.flat")) cards.mount(); });

// ---------- эквалайзер ----------
const BANDS = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
const PRESETS = {
  flat: ["Ровный", [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]], bass: ["Бас", [7, 6, 4.5, 2, 0, 0, 0, 0, 0, 0]],
  treble: ["Высокие", [0, 0, 0, 0, 0, 0.5, 2, 4, 5, 6]], vocal: ["Голос", [-3, -2.5, -1, 1, 3, 4, 3.5, 2, 0, -1]],
  rock: ["Рок", [4.5, 3.5, 2, 0, -1, -0.5, 1.5, 3, 4, 4]], hiphop: ["Хип-хоп", [6, 5, 2.5, 1.5, -1, -1, 1, 0.5, 2, 3]],
  electro: ["Электроника", [5, 4.5, 1.5, 0, -1.5, 1, 0.5, 1.5, 4, 5]], acoustic: ["Акустика", [3, 2.5, 1.5, 0.5, 1, 1, 2, 2.5, 2.5, 1.5]],
  quiet: ["Тихо ночью", [4, 3.5, 2, 0, 0, 1, 2, 2, 3, 3]],
};
const eqGains = () => (S.eq.on && S.eq.gains.some(Boolean) ? S.eq.gains : []);
let eqTimer;
/** Применяет настройку и показывает её во всех открытых эквалайзерах. */
function eqChanged() {
  document.querySelectorAll(".eqbox").forEach((b) => b.show());
  clearTimeout(eqTimer);
  eqTimer = setTimeout(() => { engine.setSound(); save(); }, 60);
}
function eqBox() {
  const on = el("input", { type: "checkbox", onchange: (e) => { S.eq.on = e.target.checked; eqChanged(); } });
  const chips = Object.entries(PRESETS).map(([key, [textContent, gains]]) => Object.assign(el("button", {
    className: "chip", textContent, onclick: () => { S.eq = { on: true, preset: key, gains: [...gains] }; eqChanged(); } }), { key }));
  const bands = BANDS.map((_, i) => eqBand(i));
  const box = el("div", { className: "eqbox" }, el("label", { className: "row" }, on, "Эквалайзер включён"),
    el("div", { className: "presets" }, ...chips), el("div", { className: "bands" }, ...bands));
  box.show = () => {
    on.checked = S.eq.on;
    box.classList.toggle("off", !S.eq.on);
    chips.forEach((c) => c.classList.toggle("on", S.eq.on && c.key === S.eq.preset));
    bands.forEach((b) => b.show());
  };
  box.show();
  return box;
}
function eqBand(i) {
  const label = BANDS[i] < 1000 ? BANDS[i] : BANDS[i] / 1000 + "к", value = el("i"), slot = el("span", { className: "slot" }, el("span"));
  const b = el("div", { className: "band", tabIndex: 0 }, value, slot, el("b", { textContent: label }));
  b.setAttribute("role", "slider"); b.setAttribute("aria-label", `${BANDS[i]} Гц`);
  b.setAttribute("aria-valuemin", -12); b.setAttribute("aria-valuemax", 12);
  b.show = () => {
    const g = S.eq.gains[i];
    b.style.setProperty("--v", (g + 12) / 24);
    value.textContent = g > 0 ? "+" + g : g < 0 ? "−" + -g : "0";
    b.setAttribute("aria-valuenow", g);
  };
  const set = (g) => {
    g = Math.max(-12, Math.min(12, Math.round(g * 2) / 2));
    if (g === S.eq.gains[i]) return;
    S.eq.gains = S.eq.gains.with ? S.eq.gains.with(i, g) : S.eq.gains.map((x, k) => (k === i ? g : x));
    Object.assign(S.eq, { on: true, preset: "" });
    eqChanged();
  };
  const drag = (e) => { const r = slot.getBoundingClientRect(); set(12 - ((e.clientY - r.top) / r.height) * 24); };
  slot.onpointerdown = (e) => { slot.setPointerCapture(e.pointerId); drag(e); };
  slot.onpointermove = (e) => { if (slot.hasPointerCapture(e.pointerId)) drag(e); };
  slot.ondblclick = () => set(0);
  b.onkeydown = (e) => {
    const d = { ArrowUp: 0.5, ArrowDown: -0.5 }[e.key];
    if (d) { e.preventDefault(); e.stopPropagation(); set(S.eq.gains[i] + d); }
  };
  return b;
}

const views = {
  eq() {
    return [el("h1", { textContent: "Эквалайзер" }), eqBox(),
      el("p", { textContent: "Двигайте полосы вверх и вниз. Если усилить одни частоты, остальные станут чуть тише: так звук не хрипит." })];
  },
  more() {
    return [el("h1", { textContent: "Прочее" }), el("div", { className: "lines" },
      ...Object.entries(MORE).map(([tab, [name, ic, note]]) => el("button", { className: "line", onclick: () => go(tab) },
        icon(ic), el("b", { textContent: name }), el("i", { textContent: note() }), icon("forward"))))];
  },
  wave() {
    const on = S.wave.on && current();
    const fresh = !picker().box || $("#view").dataset.key !== "wave,";
    const orb = el("div", { id: "wave", className: on && play.playing ? "live" : "" },
      el("button", { id: "wave-play", className: waveBusy ? "busy" : "", title: on ? "Играть или пауза" : "Включить волну", onclick: () => (on ? engine.toggle() : startWave()) },
        icon(on && play.playing ? "pause" : "play")),
      el("h1", { textContent: waveName() }), el("p", { textContent: waveNote() }));
    // Продолжаем вращение с того же места, когда экран перерисован.
    orb.style.setProperty("--spin", `-${(performance.now() / 1000) % 126}s`);
    if (hasTaste()) return [el("div", { className: "wave-page" }, picker().build(fresh), orb)];
    const out = [orb];
    if (!hasTaste()) {
      const input = el("input", { className: "field", placeholder: "Любимый исполнитель или песня", enterKeyHint: "go" });
      out.push(el("form", { className: "row", onsubmit: async (e) => {
        e.preventDefault();
        const query = input.value.trim();
        if (!query) return;
        input.blur();
        try {
          const found = await invoke("search", { query, videos: false });
          if (!found.length) return toast("Ничего не нашлось");
          S.wave.start = found.slice(0, 3); save(); startWave();
        } catch (err) { toast(String(err)); }
      } }, input, el("button", { className: "btn main", textContent: "Начать" })));
    }
    return out;
  },
  search() {
    const input = el("input", { className: "field", type: "search", placeholder: S.find === "playlists" ? "Название или ссылка на плейлист" : "Трек, исполнитель, альбом", value: S.query, enterKeyHint: "search" });
    const chip = (name, kind) => el("button", {
      type: "button", className: "chip" + (S.find === kind ? " on" : ""), textContent: name,
      onclick: () => { S.find = kind; S.query = input.value; S.query.trim() ? find() : draw(); },
    });
    const found = ["artists", "playlists"].includes(S.find) ? (S.find === "artists" ? S.artists : S.playlists).map((c) => el("div", { className: "track" },
      el("button", { className: "now" + (c.round ? " round" : ""), onclick: () => openPage(c.id, c.title) }, el("img", { src: c.thumb || "", alt: "", loading: "lazy" }),
        el("span", { className: "meta" }, el("b", { textContent: c.title }), el("i", { textContent: c.subtitle })), icon("forward"))))
      : rows(S.results, { single: true });
    return [
      el("form", { className: "row", onsubmit: (e) => { e.preventDefault(); S.query = input.value; input.blur(); find(); } },
        input, el("button", { className: "btn main", textContent: "Найти" })),
      el("div", { className: "row kinds" }, chip("Песни", "songs"), chip("Видео", "videos"), chip("Исполнители", "artists"), chip("Плейлисты", "playlists")),
      ...(S.busy ? [el("p", { textContent: "Ищу…" })]
        : found.length ? found
        : [el("p", { textContent: S.searched ? "Ничего не нашлось. Попробуйте другой запрос или вкладку «Видео»." : "Введите название, чтобы найти музыку." })]),
    ];
  },
  favs() {
    return [el("h1", { textContent: "Избранное" }), el("div", { className: "row" }, ...listButtons(S.favs)),
      ...(S.favs.length ? rows(S.favs, {}) : [el("p", { textContent: "Нажмите на сердечко в плеере, и трек появится здесь." })])];
  },
  lists() {
    const l = S.lists.find((l) => l.id === S.list);
    if (l) {
      return [el("h1", { textContent: l.name }),
        el("div", { className: "row" }, ...listButtons(l.tracks),
          button("Переименовать", () => ask("Название плейлиста", l.name, (n) => { l.name = n; save(); draw(); })),
          button("Удалить", () => choose(`Удалить «${l.name}»?`, [["Удалить", () => { S.lists = S.lists.filter((x) => x !== l); S.list = null; save(); draw(); }], ["Отмена", () => {}]]))),
        ...(l.tracks.length ? rows(l.tracks, { list: l }) : [el("p", { textContent: "Добавляйте треки через меню «⋮» рядом с ними." })])];
    }
    return [el("h1", { textContent: "Плейлисты" }),
      el("div", { className: "row" }, button("Новый плейлист", () => newList(), true)),
      ...S.lists.map((l) => el("div", { className: "track" },
        el("button", { className: "now", onclick: () => { S.list = l.id; draw(); } },
          el("img", { src: l.tracks[0]?.thumb || "", alt: "" }),
          el("span", { className: "meta" }, el("b", { textContent: l.name }), el("i", { textContent: `Треков: ${l.tracks.length}` })))))];
  },
  saved() {
    return [el("h1", { textContent: "Скачанное" }), el("div", { className: "row" }, ...listButtons(S.saved)),
      saving.size ? el("p", { textContent: `Скачивается треков: ${saving.size}` }) : null,
      ...(S.saved.length ? rows(S.saved, {}) : [el("p", { textContent: "Нажмите на стрелку в плеере или «Скачать» в меню трека. Скачанное играет без интернета." })])].filter(Boolean);
  },
  queue() {
    return [el("h1", { textContent: "Очередь" }),
      el("label", { className: "row" },
        el("input", { type: "checkbox", checked: S.radio, onchange: (e) => { S.radio = e.target.checked; save(); extend(); } }),
        "Продолжать похожими треками"),
      ...(S.queue.length ? rows(S.queue, { queue: true }) : [el("p", { textContent: "Очередь пуста. Включите что-нибудь из поиска." })])];
  },
  settings() {
    const hidden = S.banned.tracks.length + S.banned.artists.length;
    const tune = [el("h1", { textContent: "Моя волна" }),
      el("p", { textContent: `Скрыто треков: ${S.banned.tracks.length}, исполнителей: ${S.banned.artists.length}. История и оценки хранятся ${cloud.on ? "на ваших устройствах и вашем Google Диске" : "только на этом устройстве"}.` }),
      el("div", { className: "row" },
        hidden ? button("Вернуть скрытое", () => { S.banned = { tracks: [], artists: [] }; save(); draw(); drawBar(); }) : null,
        button("Забыть историю", () => choose("Забыть, что вы слушали?", [["Забыть", () => { S.stats = {}; S.wave.start = []; S.sync.cleared = Date.now(); cloud.last = 0; save(); syncSoon(); draw(); }], ["Отмена", () => {}]])))];
    const sound = [el("h1", { textContent: "Воспроизведение" }),
      el("label", { className: "row" },
        el("input", { type: "checkbox", checked: S.level, onchange: (e) => { S.level = e.target.checked; engine.setSound(); save(); draw(); } }),
        "Одинаковая громкость треков"),
      S.level && current() ? loudnessNote(current()) : null,
      el("p", { textContent: "Плавный переход между треками" }),
      el("div", { className: "row" }, ...[[0, "Выкл"], [3, "3 с"], [5, "5 с"], [8, "8 с"], [12, "12 с"]].map(([sec, textContent]) =>
        el("button", { className: "chip" + (S.fade === sec ? " on" : ""), textContent, onclick: () => { S.fade = sec; engine.setSound(); save(); draw(); } }))),
      el("label", { className: "row" },
        el("input", { type: "checkbox", checked: S.uncensored, onchange: (e) => {
          S.uncensored = e.target.checked; save();
          invoke("set_uncensored", { on: S.uncensored }).catch((err) => toast(String(err)));
        } }),
        "Искать версии без цензуры"),
      el("p", { textContent: "Плеер ставит вместо трека перезалив без цензуры или старую загрузку той же песни. Если выбрал не то, откройте меню трека и нажмите «Другая версия»." })];
    const parts = [this.account(), cloudView(), sound, cacheView(), tune, updateView()];
    // Готовое обновление показываем первым.
    if (upd.found || upd.busy) parts.unshift(parts.pop());
    return parts.flat().filter(Boolean);
  },
  account() {
    return S.loggedIn
      ? [el("h1", { textContent: "Аккаунт" }), el("p", { textContent: "Вы вошли в YouTube." }),
        button("Выйти", async () => {
          try { await invoke("logout"); } catch (e) { toast(String(e)); }
          S.loggedIn = false; draw();
        })]
      : [el("h1", { textContent: "Аккаунт" }),
        el("p", { textContent: "YouTube может не отдавать музыку без входа. Откроется страница входа Google; пароль плеер не видит, а данные входа хранит только на этом устройстве." }),
        el("p", { textContent: "Google может ограничить аккаунт, которым пользуются в сторонних плеерах. Лучше завести отдельный." }),
        button("Войти в YouTube", async () => {
          try {
            S.loggedIn = await invoke("login");
            if (S.loggedIn) { toast("Вход выполнен"); warmUp(); draw(); }
          } catch (e) { toast(String(e)); }
        }, true)];
  },
};
function draw() {
  for (const b of document.querySelectorAll("#nav button")) b.classList.toggle("on", b.dataset.tab === S.tab || (b.dataset.tab === "more" && S.tab in MORE));
  const page = S.pages.at(-1);
  const v = $("#view"), key = [S.tab, S.list, ...S.pages.map((p) => p.id)].join(), top = v.dataset.key === key ? v.scrollTop : 0;
  if (S.tab === "wave" && !page && v.dataset.key === key && refreshWave()) return;
  v.replaceChildren(...(page ? pageView(page) : views[S.tab]()));
  document.body.classList.toggle("on-wave", S.tab === "wave" && !page);
  if (S.tab === "wave" && !page && $("#wheel")) picker().mount();
  if (page || S.tab in MORE) v.prepend(el("button", { className: "back" + (S.list || page ? " always" : ""), title: "Назад", onclick: goBack }, icon("back")));
  if (v.dataset.key !== key) {
    // Едем в ту сторону, где на панели лежит новая вкладка.
    const depth = page ? 4 + S.pages.length : S.list ? 4 : S.tab in MORE ? 3 : ["search", "wave", "more"].indexOf(S.tab);
    const side = depth < +v.dataset.depth ? -1 : 1;
    v.dataset.depth = depth;
    animate(v, [{ opacity: 0, transform: `translateX(${36 * side}px)` }, { opacity: 1, transform: "none" }], 340);
    appear(v);
  }
  v.dataset.key = key; v.scrollTop = top;
  mark();
}
/** Строки и карточки появляются по очереди. */
function appear(v) {
  if (calm.matches) return;
  [...v.querySelectorAll(".track, .line, .tile")].slice(0, 14).forEach((e, i) =>
    e.animate([{ opacity: 0, transform: "translateY(10px)" }, { opacity: 1, transform: "none" }],
      { duration: 320, delay: i * 28, easing: EASE, fill: "backwards" }));
}
let searchNo = 0;
async function find() {
  const no = ++searchNo, query = S.query.trim();
  if (!query) return;
  // Ссылку на плейлист YouTube открываем сразу.
  const link = query.match(/(?:youtube\.com|youtu\.be)\S*[?&]list=([\w-]+)/);
  if (link) return openPage("VL" + link[1], "Плейлист");
  S.busy = true; draw();
  const kind = S.find;
  let found = [];
  try {
    found = kind === "artists" ? await invoke("search_artists", { query }) : kind === "playlists" ? await invoke("search_playlists", { query }) : await invoke("search", { query, videos: kind === "videos" });
  } catch (e) { toast(String(e)); }
  if (no !== searchNo) return;
  Object.assign(S, { busy: false, searched: true, [["artists", "playlists"].includes(kind) ? kind : "results"]: found });
  if (S.tab === "search" && !S.pages.length) { draw(); appear($("#view")); }
}

// ---------- диалоги ----------
const dialog = $("#dialog");
dialog.onclick = (e) => { if (e.target === dialog) dialog.close(); };
function choose(title, items) {
  dialog.replaceChildren(el("b", { textContent: title }),
    ...items.filter(Boolean).map(([textContent, f]) => el("button", { textContent, onclick: () => { dialog.close(); f(); } })));
  dialog.showModal();
}
function ask(title, value, done) {
  const input = el("input", { className: "field", value, maxLength: 100 });
  dialog.replaceChildren(el("form", { onsubmit: (e) => { e.preventDefault(); const v = input.value.trim(); if (v) { dialog.close(); done(v); } } },
    el("b", { textContent: title }), input, el("button", { textContent: "Сохранить" })));
  dialog.showModal(); input.select();
}
function newList(track) {
  ask("Название плейлиста", "", (name) => {
    S.lists.push({ id: String(Date.now()), name, tracks: track ? [track] : [] });
    save(); draw();
  });
}
function toggleFav(t) {
  S.favs = isFav(t) ? S.favs.filter((f) => f.id !== t.id) : [t, ...S.favs];
  if (isFav(t) && S.wave.on) Wave.react(waveSession, t, "like");
  if (isFav(t)) S.banned.tracks = S.banned.tracks.filter((b) => b.id !== t.id);
  save(); drawBar();
  if (S.tab === "favs") draw();
}
function enqueue(t, next) {
  if (!S.queue.length) return playList([t], 0);
  S.queue.splice(next ? S.index + 1 : S.queue.length, 0, t);
  queueEdited(); toast(next ? "Сыграет следующим" : "Добавлено в очередь");
}
let swapped = null;
/** Узнаёт, играет ли вместо трека перезалив, чтобы честно показать это в плеере. */
async function checkSwap() {
  const t = current();
  swapped = null;
  if (!t) return;
  const yes = await invoke("replaced", { id: t.id }).catch(() => false);
  if (current() === t && yes) { swapped = t.id; drawBar(); }
}
async function pickVersion(t) {
  toast("Ищу другие версии…");
  let found;
  try { found = await invoke("versions", { track: t }); } catch (e) { return toast(String(e)); }
  const use = async (version) => {
    if (version) S.versions[t.id] = version; else delete S.versions[t.id];
    save();
    try { await invoke("choose_version", { id: t.id, version }); } catch (e) { return toast(String(e)); }
    // Скачана прежняя версия: заменяем файл новой.
    if (isSaved(t)) {
      try { await invoke("remove_download", { id: t.id }); } catch (e) { return toast(String(e)); }
      S.saved = S.saved.filter((x) => x.id !== t.id);
      saveTracks([t]);
    }
    if (current()?.id === t.id) { engine.load(true); checkSwap(); } else toast("Версия запомнена");
  };
  choose(found.length ? "Другая версия" : "Других версий не нашлось", [
    ...found.slice(0, 15).map((v) => [
      `${S.versions[t.id] === v.id ? "✓ " : ""}${v.title}\n${v.channel} · ${time(v.duration)}${v.age ? " · " + v.age : ""}`, () => use(v.id)]),
    ["Играть как есть", () => use(t.id)],
    S.versions[t.id] && ["Выбирать автоматически", () => use(null)],
  ]);
}
function menu(t, i, { queue, list }) {
  choose(t.title, [
    !queue && ["Играть следующим", () => enqueue(t, true)],
    !queue && ["В конец очереди", () => enqueue(t, false)],
    ["Открыть исполнителя", () => openArtist(t)],
    saving.has(t.id) ? null : isSaved(t) ? ["Удалить скачанный файл", () => removeSaved(t)] : ["Скачать", () => saveTracks([t])],
    isAndroid && isSaved(t) && ["Сохранить копию в папку «Музыка»", async () => {
      try { await invoke("export", { id: t.id }); toast("Сохранено в «Музыка/Syren»"); } catch (e) { toast(String(e)); }
    }],
    ["Другая версия", () => pickVersion(t)],
    ["Волна по этому треку", () => startWave({ name: t.title, tracks: [t] })],
    [isFav(t) ? "Убрать из избранного" : "В избранное", () => toggleFav(t)],
    [isBanned(t) ? "Вернуть в волну" : "Не нравится", () => {
      if (!isBanned(t)) return dislike(t);
      S.banned.tracks = S.banned.tracks.filter((b) => b.id !== t.id); save(); drawBar();
    }],
    Wave.artistKey(t) && !S.banned.artists.includes(Wave.artistKey(t)) && ["Скрыть исполнителя из волны", () => dislike(t, true)],
    ["Добавить в плейлист", () => choose("Добавить в плейлист", [
      ...S.lists.map((l) => [l.name, () => {
        if (l.tracks.some((x) => x.id === t.id)) return toast("Трек уже в плейлисте");
        l.tracks.push(t); save(); toast("Добавлено"); if (S.tab === "lists") draw();
      }]),
      ["Новый плейлист…", () => newList(t)]])],
    list && ["Убрать из плейлиста", () => { list.tracks.splice(i, 1); save(); draw(); }],
    queue && i !== S.index && ["Убрать из очереди", () => {
      // Очередь могла сдвинуться, пока меню было открыто.
      const at = S.queue.indexOf(t);
      if (at < 0 || at === S.index) return;
      S.queue.splice(at, 1);
      if (at < S.index) S.index--;
      queueEdited();
    }],
  ]);
}

// ---------- панель плеера ----------
/** Закрашивает пройденную часть ползунка. */
const fill = (r) => r.style.setProperty("--p", (100 * r.value) / (r.max || 1) + "%");
function drawBar() {
  const t = current();
  $("#bar").hidden = !t;
  if (!t) return;
  listen();
  if (play.pos !== clock.pos) clock = { pos: play.pos, at: performance.now() };
  if (play.pos > 5) failures = 0;
  $("#title").textContent = t.title;
  $("#artist").textContent = t.artist + (swapped === t.id ? " · другая версия" : "");
  if ($("#cover").getAttribute("src") !== (t.thumb || "")) {
    $("#cover").src = t.thumb || "";
    setGlow(t.thumb || "");
    animate($("#cover"), [{ opacity: 0.2, transform: "scale(.92)" }, { opacity: 1, transform: "none" }], 420);
    animate($("#open .meta"), [{ opacity: 0, transform: "translateY(8px)" }, { opacity: 1, transform: "none" }], 320);
  }
  $("#play use").setAttribute("href", play.playing ? "#i-pause" : "#i-play");
  $("#play").classList.toggle("wait", play.waiting);
  $("#fav").classList.toggle("on", isFav(t));
  $("#dislike").classList.toggle("on", isBanned(t));
  $("#download").className = saving.has(t.id) ? "busy" : isSaved(t) ? "on" : "";
  if (S.tab === "wave" && S.wave.on && $("#wave")) {
    $("#wave").className = play.playing ? "live" : "";
    $("#wave-play use").setAttribute("href", play.playing ? "#i-pause" : "#i-play");
  }
  $("#repeat").className = S.repeat === "off" ? "" : S.repeat === "one" ? "on one" : "on";
  $("#dur").textContent = time(play.dur);
  $("#seek").max = play.dur || 1;
  if (!seeking) { $("#seek").value = play.pos; $("#pos").textContent = time(play.pos); }
  fill($("#seek"));
}
$("#seek").oninput = (e) => { seeking = true; $("#pos").textContent = time(e.target.value); fill(e.target); };
$("#seek").onchange = (e) => { play.pos = +e.target.value; engine.seek(play.pos); seeking = false; };
$("#play").onclick = () => { failures = 0; engine.toggle(); };
$("#next").onclick = () => engine.step(1);
$("#prev").onclick = () => engine.step(-1);
$("#fav").onclick = () => {
  toggleFav(current());
  animate($("#fav svg"), [{ transform: "scale(.6)" }, { transform: "scale(1.35)" }, { transform: "none" }], 380);
};
$("#dislike").onclick = () => {
  const t = current();
  if (!isBanned(t)) return dislike(t);
  S.banned.tracks = S.banned.tracks.filter((b) => b.id !== t.id); save(); drawBar();
};

// ---------- текст песни ----------
const words = { on: false, id: null, lines: [], synced: false, now: -1, touched: 0, cache: new Map() };
/** Последнее известное место в песне: плеер сообщает его редко, между сообщениями досчитываем сами. */
let clock = { pos: 0, at: 0 };
function showPanel(now) {
  words.on = now === "words";
  $("#bar").classList.toggle("panel", !!now);
  $("#words").classList.toggle("on", words.on);
  $("#eq-open").classList.toggle("on", now === "eq");
  $("#lyrics").hidden = !words.on;
  $("#shift").hidden = !words.on || !words.synced;
  $("#eqpanel").hidden = now !== "eq";
  $("#eqpanel").replaceChildren(...(now === "eq" ? [eqBox()] : []));
  $("#eqpanel .chip.on")?.scrollIntoView({ block: "nearest", inline: "center" });
}
/** Место обложки в развёрнутом плеере занимает текст песни или эквалайзер. Повторное нажатие возвращает обложку. */
function openPanel(name) {
  const full = $("#bar").classList.contains("full"), was = words.on ? "words" : $("#eqpanel").hidden ? "" : "eq";
  const now = full && was === name ? "" : name;
  if (!full) openPlayer();
  showPanel(now);
  if (!now) return;
  $("#bar").scrollTo({ top: 0, behavior: "smooth" });
  animate($(words.on ? "#lyrics" : "#eqpanel"), [{ opacity: 0, transform: "translateY(16px)" }, { opacity: 1, transform: "none" }], 320);
  if (words.on) { words.now = -1; loadWords(); }
}
$("#words").onclick = () => openPanel("words");
$("#eq-open").onclick = () => openPanel("eq");
async function loadWords() {
  const t = current(), box = $("#lyrics");
  if (!t || words.id === t.id) return;
  Object.assign(words, { id: t.id, lines: [], synced: false, now: -1 });
  const note = (text) => { box.replaceChildren(el("p", { className: "note", textContent: text })); box.scrollTop = 0; };
  $("#shift").hidden = true;
  let found = words.cache.get(t.id);
  if (found === undefined) {
    note("Ищу текст…");
    // Вместо трека может играть перезалив другой длины: ждём, пока плеер узнает настоящую.
    for (let i = 0; i < 30 && play.real !== t.id && words.id === t.id; i++) await new Promise((r) => setTimeout(r, 100));
    const duration = play.real === t.id ? Math.round(play.dur) : t.duration;
    try { found = await invoke("lyrics", { track: { ...t, duration } }); } catch (e) {
      if (words.id === t.id) { note(String(e)); words.id = null; }
      return;
    }
    words.cache.set(t.id, found);
  }
  if (words.id !== t.id) return;
  if (!found) return note("Текста этой песни нет в базе");
  Object.assign(words, { lines: found.lines, synced: found.synced });
  box.classList.toggle("synced", found.synced);
  $("#shift").hidden = !found.synced;
  drawShift();
  box.replaceChildren(...(found.synced ? [] : [el("p", { className: "hint", textContent: "Без подсветки: в базе нет времени строк" })]), ...found.lines.map((l) => el("p", {
    textContent: l.text || (found.synced ? "♪" : "\u00a0"),
    onclick: found.synced ? () => { words.touched = 0; const at = Math.max(0, l.at + (S.shifts[t.id] || 0)); engine.seek(at); clock = { pos: at, at: performance.now() }; } : null,
  })));
  box.scrollTop = 0;
}
/** Подсвечивает строку, которая поётся сейчас. */
function followWords() {
  if (!words.on || !words.synced || document.hidden || !$("#bar").classList.contains("full")) return;
  const pos = clock.pos + (play.playing && !play.waiting ? Math.min(1, (performance.now() - clock.at) / 1000) : 0);
  const shift = S.shifts[words.id] || 0;
  let i = words.lines.findIndex((l) => l.at + shift > pos + 0.15);
  i = (i < 0 ? words.lines.length : i) - 1;
  if (i === words.now) return;
  words.now = i;
  const box = $("#lyrics");
  [...box.children].forEach((p, k) => p.classList.toggle("on", k === i));
  // Пока человек листает сам, не отбираем у него прокрутку.
  if (performance.now() - words.touched < 4000 && words.touched) return;
  const p = box.children[Math.max(0, i)];
  if (p) box.scrollTo({ top: p.offsetTop - box.clientHeight / 2 + p.offsetHeight / 2, behavior: calm.matches ? "instant" : "smooth" });
}
/** Сдвигает строки: `sec` больше нуля — подсвечивать позже. */
function shiftWords(sec) {
  const v = Math.round(((S.shifts[words.id] || 0) + sec) * 2) / 2;
  if (v) S.shifts[words.id] = v; else delete S.shifts[words.id];
  words.now = -2; words.touched = 0;
  save(); drawShift(); followWords();
}
function drawShift() {
  const v = S.shifts[words.id] || 0;
  $("#shift span").textContent = v ? `${v > 0 ? "+" : "−"}${Math.abs(v)} с` : "строки";
}
$("#later").onclick = () => shiftWords(0.5);
$("#earlier").onclick = () => shiftWords(-0.5);
setInterval(followWords, 100);
for (const e of ["wheel", "touchmove"]) $("#lyrics").addEventListener(e, () => { words.touched = performance.now(); }, { passive: true });

$("#shuffle").onclick = () => {
  S.queue = [...S.queue.slice(0, S.index + 1), ...shuffled(S.queue.slice(S.index + 1))];
  queueEdited(); toast("Очередь перемешана");
};
$("#repeat").onclick = () => {
  S.repeat = { off: "all", all: "one", one: "off" }[S.repeat];
  engine.repeat(); save(); drawBar();
  toast({ off: "Повтор выключен", all: "Повтор очереди", one: "Повтор трека" }[S.repeat]);
};
$("#volume").oninput = (e) => { S.volume = +e.target.value; fill(e.target); engine.setVolume(); save(); };
$("#open").onclick = (e) => {
  if (!$("#bar").classList.contains("full")) openPlayer();
  else if (e.target.id === "artist") openArtist(current());
};
$("#download").onclick = () => {
  const t = current();
  if (saving.has(t.id)) return;
  isSaved(t) ? choose("Трек скачан", [["Удалить файл", () => removeSaved(t)], ["Оставить", () => {}]]) : saveTracks([t]);
};
/** Вся очередь в развёрнутом плеере: сыгранное, текущий трек и следующие. */
let shownIndex = -1;
function drawNext() {
  if (!$("#bar").classList.contains("full")) { shownIndex = -1; return; }
  const list = $("#next-list"), top = list.scrollTop;
  // Очень длинную очередь показываем частью вокруг текущего трека.
  const from = Math.max(0, S.index - 100);
  list.replaceChildren(...S.queue.slice(from).map((t, k) => trackRow(t, from + k, S.queue, { queue: true })));
  mark();
  list.scrollTop = top;
  if (shownIndex === S.index) return;
  // Сменился трек: подводим список к нему, оставляя на виду предыдущий.
  const row = list.children[S.index - from], to = row ? row.offsetTop - row.offsetHeight : 0;
  list.scrollTo({ top: to, behavior: shownIndex < 0 || calm.matches ? "instant" : "smooth" });
  shownIndex = S.index;
}
$("#close").onclick = closePlayer;
$("#next-list").addEventListener("scroll", nearListEnd, { passive: true });
$("#view").addEventListener("scroll", nearListEnd, { passive: true });
for (const b of document.querySelectorAll("#nav button")) b.onclick = () => go(b.dataset.tab);
document.addEventListener("keydown", (e) => {
  if (e.target.matches("input, button") || dialog.open || tune.open || !current()) return;
  const f = { Space: () => engine.toggle(), ArrowRight: () => engine.seek(play.pos + 5), ArrowLeft: () => engine.seek(Math.max(0, play.pos - 5)) }[e.code];
  if (f) { e.preventDefault(); f(); }
});

/** Заранее готовит JS-плеер YouTube: в первый раз это занимает несколько секунд. */
function warmUp() {
  const t = current() || S.favs[0];
  if (S.loggedIn) invoke("loudness", { id: t ? t.id : "5NV6Rdv1a3I" }).catch(() => {});
}

(async () => {
  const r = await invoke("init");
  base = r.base; S.loggedIn = r.loggedIn; isAndroid = r.android;
  S.saved = await invoke("downloads").catch(() => []);
  const saved = r.library || {};
  // Прежние версии не знали новых настроек: недостающее берём из значений по умолчанию.
  for (const k of ["wave", "eq", "banned"]) if (saved[k]) saved[k] = { ...S[k], ...saved[k] };
  // До 1.5 занятия хранились вместе с настроениями.
  if (saved.wave && ["party", "workout", "focus", "sleep"].includes(saved.wave.mood)) Object.assign(saved.wave, { activity: saved.wave.mood, mood: "" });
  for (const k of Object.keys(saved)) if (saved[k] === null && k !== "sync") delete saved[k];
  Object.assign(S, saved);
  $("#volume").value = S.volume; fill($("#volume"));
  document.body.classList.toggle("android", r.android);
  engine = r.android ? new AndroidEngine() : new WebEngine();
  engine.setSound();
  if (r.android && current()) {
    const s = await invoke("native", { command: "state", args: {} }).catch(() => null);
    if (s?.foreign) await engine.adopt(); else if (!s?.count) engine.load(false);
  }
  heard.t = current() || null;
  S.sync ||= Sync.empty();
  // Прослушанное в машине, пока экран плеера был закрыт.
  for (const h of r.heard || []) if (h.track?.id) Wave.learn(S.stats, h.track, h.kind, h.at || Date.now());
  Sync.stamp(S.sync, S); statsChanged();
  cloud.on = r.drive;
  if (!S.loggedIn) S.tab = "settings";
  draw(); drawBar(); warmUp();
  upd.version = r.version;
  window.__TAURI__.event.listen("update-progress", (e) => {
    upd.pct = e.payload;
    const p = $("#update-progress");
    if (p) p.textContent = upd.pct < 100 ? `Скачиваю… ${upd.pct}%` : "Устанавливаю…";
  });
  setTimeout(checkUpdate, 4000);
  setInterval(checkUpdate, 12 * 3600e3);
  syncNow();
  setInterval(syncNow, 5 * 60e3);
  // Вернулись в плеер: на другом устройстве за это время могло что-то измениться.
  document.addEventListener("visibilitychange", () => { if (!document.hidden && Date.now() - cloud.at > 60e3) syncNow(); });
})();
