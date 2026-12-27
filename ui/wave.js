"use strict";
/** «Моя волна»: подбор треков по вкусу. Без интерфейса и сети, радио передаётся снаружи. */
const Wave = (() => {
  // Насколько событие меняет отношение к треку и его исполнителю.
  // Пропуск намеренно слабый: трек могли пропустить просто под настроение.
  const FINISH = 1, SKIP = -0.1, FAV = 2, DISLIKE = -3;
  const HOUR = 3600e3, DAY = 24 * HOUR, MAX_STATS = 2000, MAX_SECONDS = 15 * 60;
  /** За столько дней интерес к давно не слушанному падает вдвое, но до нуля не доходит. */
  const HALF_LIFE = 45;
  // Переделки, которые радио YouTube подмешивает к настоящим песням.
  const JUNK = /slowed|sped\s*up|speed\s*up|nightcore|\b8d\b|reverb|type\s*beat|karaoke|караоке|минус(овка)?\b|кавер|\bcover\b|ремикс|\bremix\b|mashup|м[эе]шап|замедлен|ускорен|голосами\s|пароди|parody|bass\s*boosted|\b\d+\s*(hours?|час)/i;

  const artistKey = (t) => (t.artist || "").split(/,| и | & | feat/i)[0].trim().toLowerCase();
  // Одна песня в разных изданиях: «Песня (Remastered)» и «Песня».
  const songKey = (t) => artistKey(t) + "|" + t.title.toLowerCase().replace(/\s*[([].*?[)\]]/g, "").trim();
  const russian = (t) => /[а-яё]/i.test(t.title + t.artist);
  /** Часть суток: ночь, утро, день, вечер. */
  const partOfDay = (now) => Math.floor(new Date(now).getHours() / 6);

  /** Записывает, чем кончилось прослушивание. `kind`: finish, skip или none. */
  function learn(stats, t, kind, now = Date.now()) {
    const s = { ...(stats[t.id] || { score: 0 }) };
    // Любовь накапливается до 5; одни пропуски не опускают трек ниже −1.
    if (kind === "finish") {
      s.score = Math.min(5, s.score + FINISH);
      s.when = [...(s.when || [0, 0, 0, 0])]; s.when[partOfDay(now)]++;
    }
    if (kind === "skip") s.score = Math.max(Math.min(s.score, -1), s.score + SKIP);
    Object.assign(s, { t, last: now });
    stats[t.id] = s;
    const ids = Object.keys(stats);
    if (ids.length > MAX_STATS) {
      ids.sort((a, b) => stats[a].last - stats[b].last).slice(0, ids.length - MAX_STATS).forEach((id) => delete stats[id]);
    }
  }

  const fade = (s, now) => Math.max(0.25, 0.5 ** ((now - s.last) / DAY / HALF_LIFE));

  /** Отношение к исполнителям: от −4 до 4. */
  function affinity({ stats, favs, banned }, now = Date.now()) {
    const a = new Map();
    const add = (t, v) => { const k = artistKey(t); if (k) a.set(k, (a.get(k) || 0) + v); };
    Object.values(stats).forEach((s) => add(s.t, s.score * fade(s, now)));
    favs.forEach((t) => add(t, FAV));
    banned.tracks.forEach((t) => add(t, DISLIKE));
    for (const [k, v] of a) a.set(k, Math.max(-4, Math.min(4, v)));
    return a;
  }

  function blocker(banned) {
    const ids = new Set(banned.tracks.map((t) => t.id)), songs = new Set(banned.tracks.map(songKey));
    const artists = new Set(banned.artists);
    return (t) => ids.has(t.id) || songs.has(songKey(t)) || artists.has(artistKey(t));
  }
  const speaks = (lang) => (t) => !lang || lang === "none" || russian(t) === (lang === "ru");

  // ---------- нынешнее прослушивание ----------
  /** Что нравится прямо сейчас. Живёт, пока играет волна, и на долгую память не влияет. */
  const session = () => ({ liked: [], from: new Map(), trust: new Map(), skips: 0 });
  /** Учитывает итог трека. Возвращает true, когда пора сменить направление. */
  function react(ses, t, kind) {
    const seed = ses.from.get(t.id);
    const trust = (k) => seed && ses.trust.set(seed, Math.max(0.05, Math.min(3, (ses.trust.get(seed) ?? 1) * k)));
    if (kind === "finish" || kind === "like") {
      ses.skips = 0; trust(1.4);
      ses.liked = [t, ...ses.liked.filter((x) => x.id !== t.id)].slice(0, 4);
    } else if (kind === "skip" || kind === "dislike") {
      trust(kind === "skip" ? 0.6 : 0.3);
      ses.liked = ses.liked.filter((x) => x.id !== t.id);
      if (++ses.skips >= 3) { ses.skips = 0; return true; }
    }
    return false;
  }

  /** Выбирает треки, от которых отталкивается подбор. */
  function seeds(p, count, now, random) {
    const pool = new Map(), blocked = blocker(p.banned), ses = p.session || session();
    const add = (t, w) => {
      if (!(w > 0) || blocked(t)) return;
      const e = pool.get(t.id) || { t, w: 0 };
      e.w += w; pool.set(t.id, e);
    };
    if (p.around) p.around.tracks.forEach((t) => add(t, 4));
    else {
      const history = Object.values(p.stats).filter((s) => s.score > 0), part = partOfDay(now);
      // Начальный выбор важен, пока плеер вас не знает.
      p.start.forEach((t) => add(t, history.length > 20 ? 0.5 : 2));
      p.favs.forEach((t) => add(t, 3));
      p.lists.forEach((l) => l.tracks.forEach((t) => add(t, 1)));
      for (const s of history) {
        const total = (s.when || []).reduce((a, b) => a + b, 0);
        // Утром чаще отталкиваемся от того, что слушают утром.
        const timely = total ? 0.6 + 1.6 * (s.when[part] / total) : 1;
        add(s.t, s.score * fade(s, now) * timely * (now - s.last < 2 * DAY ? 1.4 : 1));
      }
    }
    // То, что понравилось только что, ведёт волну за собой.
    ses.liked.forEach((t, i) => add(t, (p.around ? 3 : 5) / (i + 1)));
    for (const e of pool.values()) e.w *= ses.trust.get(e.t.id) ?? 1;
    const right = speaks(p.lang), fits = [...pool.values()].some((e) => right(e.t));

    const out = [], used = new Set();
    while (out.length < count && pool.size) {
      let all = [...pool.values()];
      if (fits) all = all.filter((e) => right(e.t));
      // Второй трек того же исполнителя берём, только если других нет.
      const fresh = all.filter((e) => !used.has(artistKey(e.t)));
      if (fresh.length) all = fresh;
      if (!all.length) break;
      let r = random() * all.reduce((s, e) => s + e.w, 0);
      const e = all.find((e) => (r -= e.w) <= 0) || all.at(-1);
      pool.delete(e.t.id); used.add(artistKey(e.t)); out.push(e.t);
    }
    return out;
  }

  /** Какие радио YouTube подходят занятию и настроению. */
  const KINDS = {
    wake: ["happy", "calm"], road: ["energy", "happy"], focus: ["focus"], workout: ["workout"], sleep: ["sleep"], party: ["party"],
    energy: ["energy"], happy: ["happy"], calm: ["calm"], sad: ["sad"], romance: ["romance"],
  };

  /**
   * Какие признаки песни подходят настроению: точно, отчасти и совсем нет.
   * YouTube включает в «грустное» радио что угодно, поэтому каждую песню проверяем сами.
   */
  const FITS = {
    sad: ["sad", "calm sleep", "party energy workout happy"],
    calm: ["calm sleep", "sad romance focus", "party energy workout"],
    energy: ["energy workout", "party", "sleep calm sad"],
    happy: ["happy", "party", "sad sleep calm"],
    romance: ["romance", "", "party workout energy"],
    workout: ["workout energy", "", "sleep calm sad"],
    party: ["party", "", "sleep calm sad"],
    focus: ["focus", "calm", "party"],
    sleep: ["sleep", "calm", "party energy workout"],
    wake: ["happy", "calm party energy", "sad sleep"],
    road: ["energy happy", "party workout", "sleep sad"],
  };
  // Песен проверяем понемногу: каждая проверка — запрос к YouTube.
  const GOOD = 0.35, ROUNDS = 3, CHECK = 12, SOURCES = 8, FEW = 5;
  /** Нужно ли проверять песни: выбрано настроение, занятие или музыка без слов. */
  const picky = (p) => !!(FITS[p.mood] || FITS[p.activity] || p.lang === "none");
  /** Насколько песня подходит выбранному: от 1 (точно) до −1 (нет), 0 — неизвестно. */
  function fit(p, t, traits) {
    const has = traits?.[t.id];
    if (!has) return 0;
    const any = (words) => words.split(" ").filter((w) => has.includes(w)).length;
    let score = 1;
    for (const key of [p.mood, p.activity]) {
      if (!FITS[key]) continue;
      const [yes, maybe, no] = FITS[key];
      score = Math.min(score, (any(yes) ? 1 : any(maybe) ? 0.3 : 0) - 0.3 * any(no));
    }
    if (p.lang === "none") {
      if (!has.includes("wordless")) return -1;
      // У малоизвестных песен текста на YouTube может просто не быть, поэтому нужен второй признак.
      // «Грустное», «романтика» и «вечеринка» бывают почти только у песен со словами.
      const sung = any("sad romance party") && !["sad", "romance", "party"].some((m) => m === p.mood || m === p.activity);
      if ((sung || !any("focus sleep")) && !/instrumental|инструментал/i.test(t.title)) return 0;
    }
    return Math.max(-1, score);
  }

  /**
   * p: { favs, lists, stats, banned: {tracks, artists}, start, queue, mode: "mix" | "known" | "new" | "popular",
   *      activity, mood, lang: "" | "ru" | "other" | "none", around: {name, tracks} | null, session }
   * Решает, какие радио спросить у YouTube, отталкиваясь от треков `from`.
   */
  function plan(p, from) {
    const first = KINDS[p.activity] || [], second = KINDS[p.mood] || [];
    // Занятие и настроение вместе: чередуем, а первый трек спрашиваем про оба, чтобы найти общее.
    let wanted = [...new Set([first[0], second[0], first[1]].filter(Boolean))];
    if (p.mode === "popular") wanted = [...wanted, "popular"];
    if (p.mode === "new" && !wanted.length) wanted = ["", "rare"];
    if (!wanted.length) wanted = [""];
    const asks = [], ask = (t, kind, hint = false) => asks.push({ id: t.id, kind, hint });
    if (p.lang === "none") {
      // Без слов: берём только инструментальное, а настроение лишь поднимает подходящее.
      from.forEach((t) => ask(t, "instrumental"));
      if (from.length) wanted.filter((k) => k && k !== "rare").forEach((k) => ask(from[0], k, true));
    } else {
      from.forEach((t, i) => ask(t, wanted[i % wanted.length]));
      if (from.length && wanted.length > 1 && wanted[0]) ask(from[0], wanted[1]);
    }
    return asks;
  }

  /**
   * Один шаг подбора. Начинается с `{}`; пока в ответе есть `need`, вызывающий узнаёт
   * `need.radio` (в `st.answers`, по порядку) или `need.traits` (добавить в `st.traits`) и зовёт снова.
   */
  function step(p, st, opt = {}) {
    // Первую порцию под настроение делаем короче, чтобы музыка началась быстрее.
    const size = opt.size || (picky(p) && !p.queue.length ? 3 : 10), { now = Date.now(), random = Math.random } = opt;
    opt = { ...opt, size };
    const ask = (from) => {
      const asked = new Set(st.asks.map((a) => a.id + a.kind));
      st.fresh = plan(p, from).filter((a) => !asked.has(a.id + a.kind));
      st.asks.push(...st.fresh);
      st.at = "radio"; st.batch = 0; st.need = { radio: st.fresh };
      return st;
    };
    const check = (tracks, at) => { st.at = at; st.need = { traits: tracks.map((t) => t.id) }; return st; };
    const done = () => { delete st.need; st.tracks = mix(p, st, opt); return st; };
    if (!st.at) {
      Object.assign(st, { asks: [], answers: [], traits: {}, round: 0 });
      st.own = seeds(p, picky(p) ? SOURCES : 3, now, random);
      if (!st.own.length) { st.seeds = []; st.tracks = []; return st; }
      if (picky(p)) return check(st.own, "own");
      return ask(st.seeds = st.own);
    }
    if (st.at === "own") {
      // Отталкиваемся от своих песен, которые сами подходят; остальные — запасной вариант.
      // О ком YouTube ничего не знает, тот может быть удалён: такие — в последнюю очередь.
      const rated = st.own.map((t) => ({ t, f: st.traits[t.id] ? fit(p, t, st.traits) : -2 }));
      const good = rated.filter((e) => e.f >= GOOD), rest = rated.filter((e) => e.f < GOOD).sort((a, b) => b.f - a.f);
      st.good = good.map((e) => e.t);
      st.own = [...good, ...rest].map((e) => e.t);
      return ask(st.seeds = st.own.slice(0, 3));
    }
    if (!picky(p)) return done();
    if (st.at === "radio") st.round++;
    const tracks = st.at === "check" ? mix(p, st, { ...opt, sure: true }) : [];
    if (tracks.length < size && st.batch < 2) {
      st.batch++;
      st.seen = st.seen || {};
      const list = mix(p, st, { ...opt, size: CHECK, checking: true });
      list.forEach((t) => (st.seen[t.id] = 1));
      if (list.length) return check(list, "check");
    }
    if (tracks.length < size && st.round < ROUNDS) {
      // Мало подходящего: ищем дальше от того, что уже подошло.
      const used = new Set(st.asks.map((a) => a.id)), next = [...tracks, ...st.own].filter((t) => !used.has(t.id)).slice(0, 3);
      if (next.length && ask(next).fresh.length) return st;
    }
    return done();
  }

  /** Подбирает порцию волны. radio(id, kind) возвращает похожие треки, traits(ids) — признаки песен. Результат: { tracks, seeds }. */
  async function build(p, radio, opt = {}, traits = async () => ({})) {
    const st = step(p, {}, opt);
    while (st.need) {
      if (st.need.radio) {
        const answers = await Promise.allSettled(st.need.radio.map((a) => radio(a.id, a.kind)));
        st.answers.push(...answers.map((a) => a.value || null));
        if (st.answers.every((a) => !a)) throw answers[0].reason;
      } else Object.assign(st.traits, await traits(st.need.traits));
      step(p, st, opt);
    }
    return { tracks: st.tracks, seeds: st.seeds };
  }

  /** Выбирает лучшее из ответов YouTube. `checking` — отбор на проверку, `sure` — только точно подходящее. */
  function mix(p, st, { size = 10, now = Date.now(), random = Math.random, checking = false, sure = false } = {}) {
    // Если узнать признаки не вышло совсем, верим радио на слово.
    const ses = p.session || session(), strict = picky(p), blind = strict && !Object.keys(st.traits).length;
    const lists = st.asks.map((a, i) => ({ seed: a.id, hint: a.hint, tracks: st.answers[i] })).filter((l) => l.tracks);
    const liking = affinity(p, now), blocked = blocker(p.banned), right = speaks(p.lang);
    const recent = new Set(p.queue.slice(-120).map(songKey));
    const pause = (p.mode === "known" ? 3 : 24) * HOUR;
    const mine = new Map([...p.favs, ...p.lists.flatMap((l) => l.tracks)].map((t) => [t.id, t]));
    Object.values(p.stats).forEach((s) => s.score >= FINISH && mine.set(s.t.id, s.t));
    // Кто звучал недавно, тому стоит подождать.
    const tired = new Map();
    p.queue.slice(-14).forEach((t) => tired.set(artistKey(t), (tired.get(artistKey(t)) || 0) + 1));

    const pool = new Map();
    const offer = (t, score, seed, hint) => {
      const key = songKey(t), had = pool.get(key), known = mine.has(t.id);
      // Трек, похожий сразу на несколько любимых, подходит лучше.
      if (had) { had.score += 0.5; if (t.explicit && !had.t.explicit) had.t = t; return; }
      if (hint) return;
      const s = p.stats[t.id], artist = artistKey(t), like = liking.get(artist) || 0;
      if (blocked(t) || !right(t) || recent.has(key) || (s && now - s.last < pause) || t.duration > MAX_SECONDS) return;
      if (!known && (t.ugc || JUNK.test(t.title))) return;
      if (p.mode === "new" && known) return;
      const f = strict ? fit(p, t, st.traits) : 0, unknown = strict && !st.traits[t.id];
      // Проверенное и неподходящее не берём никогда, сомнительное — только если больше нечего.
      if (strict && (checking ? !unknown || st.seen?.[t.id] : (!unknown && f <= 0) || (sure && f < GOOD) || (unknown && p.lang === "none" && !blind))) return;
      score += f;
      score += random() * 0.6 + (s ? Math.min(0, s.score) * 0.5 : 0) - 0.35 * (tired.get(artist) || 0);
      if (p.mode === "new") score += like > 0 ? -1 : like * 0.3;
      else score += like * (p.mode === "known" ? 0.4 : 0.15);
      pool.set(key, { t, score, seed, familiar: known || like > 0.5, weak: strict && f < GOOD });
    };
    for (const l of lists) {
      const trust = ses.trust.get(l.seed) ?? 1;
      l.tracks.forEach((t, i) => offer(t, (1 - (0.5 * i) / l.tracks.length) * Math.min(1.3, 0.5 + trust / 2), l.seed, l.hint));
    }
    // Из своих под настроение годятся только проверенные.
    if (strict && p.mode !== "new" && p.mode !== "popular") for (const t of st.good || []) offer(t, 0.8);
    if ((p.mode === "mix" || p.mode === "known") && !p.mood && !p.activity && p.lang !== "none" && !p.around) {
      for (const t of mine.values()) if (p.mode === "known" || random() < 0.15) offer(t, p.mode === "known" ? 1 : 0.6);
    }

    let left = [...pool.values()].sort((a, b) => b.score - a.score);
    if (strict && !checking) {
      // Лучше порция поменьше, чем с чужим настроением.
      const good = left.filter((e) => !e.weak);
      left = [...good, ...left.filter((e) => e.weak).slice(0, blind ? Infinity : Math.max(0, FEW - good.length))];
    }
    const tracks = [], count = new Map(), limit = p.mode === "known" || p.around ? 3 : 2;
    // В «Разном» знакомого не больше 60 %: иначе волна замыкается на одном и том же.
    let familiar = p.mode === "mix" && !p.around ? Math.ceil(size * 0.6) : size;
    let prev = p.queue.length ? artistKey(p.queue.at(-1)) : "", prevSeed = null;
    while (tracks.length < size && left.length) {
      const ok = (e) => (count.get(artistKey(e.t)) || 0) < limit;
      const varied = (e) => ok(e) && (!e.familiar || familiar > 0) && artistKey(e.t) !== prev;
      // Чередуем источники и исполнителей, пока есть из чего выбирать.
      let i = left.findIndex((e) => varied(e) && e.seed !== prevSeed);
      if (i < 0) i = left.findIndex(varied);
      if (i < 0) i = left.findIndex((e) => ok(e) && artistKey(e.t) !== prev);
      if (i < 0) i = left.findIndex(ok);
      if (i < 0) break;
      const [e] = left.splice(i, 1);
      prev = artistKey(e.t); prevSeed = e.seed; count.set(prev, (count.get(prev) || 0) + 1);
      if (e.familiar) familiar--;
      if (e.seed) ses.from.set(e.t.id, e.seed);
      tracks.push(e.t);
    }
    return tracks;
  }

  return { learn, build, step, fit, affinity, artistKey, songKey, session, react };
})();
