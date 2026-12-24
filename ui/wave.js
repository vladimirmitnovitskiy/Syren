"use strict";
/** «Моя волна»: подбор треков по вкусу. Без интерфейса и сети, радио передаётся снаружи. */
const Wave = (() => {
  // Насколько событие меняет отношение к треку и его исполнителю.
  // Пропуск намеренно слабый: трек могли пропустить просто под настроение.
  const FINISH = 1, SKIP = -0.1, FAV = 2, DISLIKE = -3;
  const HOUR = 3600e3, MAX_STATS = 2000, MAX_SECONDS = 15 * 60;

  const artistKey = (t) => (t.artist || "").split(/,| и | & | feat/i)[0].trim().toLowerCase();
  // Одна песня в разных изданиях: «Песня (Remastered)» и «Песня».
  const songKey = (t) => artistKey(t) + "|" + t.title.toLowerCase().replace(/\s*[([].*?[)\]]/g, "").trim();

  /** Записывает, чем кончилось прослушивание. `kind`: finish, skip или none. */
  function learn(stats, t, kind, now = Date.now()) {
    const s = stats[t.id] || { score: 0 };
    // Любовь накапливается до 5; одни пропуски не опускают трек ниже −1.
    if (kind === "finish") s.score = Math.min(5, s.score + FINISH);
    if (kind === "skip") s.score = Math.max(Math.min(s.score, -1), s.score + SKIP);
    Object.assign(s, { t, last: now });
    stats[t.id] = s;
    const ids = Object.keys(stats);
    if (ids.length > MAX_STATS) {
      ids.sort((a, b) => stats[a].last - stats[b].last).slice(0, ids.length - MAX_STATS).forEach((id) => delete stats[id]);
    }
  }

  /** Отношение к исполнителям: от −4 до 4. */
  function affinity({ stats, favs, banned }) {
    const a = new Map();
    const add = (t, v) => { const k = artistKey(t); if (k) a.set(k, (a.get(k) || 0) + v); };
    Object.values(stats).forEach((s) => add(s.t, s.score));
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

  /** Выбирает треки, от которых отталкивается подбор. */
  function seeds(p, count, now, random) {
    const pool = new Map(), blocked = blocker(p.banned);
    const add = (t, w) => {
      if (w <= 0 || blocked(t)) return;
      const e = pool.get(t.id) || { t, w: 0 };
      e.w += w; pool.set(t.id, e);
    };
    p.start.forEach((t) => add(t, 2));
    p.favs.forEach((t) => add(t, 3));
    p.lists.forEach((l) => l.tracks.forEach((t) => add(t, 1)));
    Object.values(p.stats).forEach((s) => add(s.t, s.score * (now - s.last < 48 * HOUR ? 1.5 : 1)));
    const out = [], used = new Set();
    while (out.length < count && pool.size) {
      // Второй трек того же исполнителя берём, только если других нет.
      let all = [...pool.values()];
      const fresh = all.filter((e) => !used.has(artistKey(e.t)));
      if (fresh.length) all = fresh;
      let r = random() * all.reduce((s, e) => s + e.w, 0);
      const e = all.find((e) => (r -= e.w) <= 0) || all.at(-1);
      pool.delete(e.t.id); used.add(artistKey(e.t)); out.push(e.t);
    }
    return out;
  }

  /**
   * p: { favs, lists, stats, banned: {tracks, artists}, start, mode: "mix" | "known" | "new", queue }
   * radio(id) возвращает похожие треки. Результат: { tracks, seeds }.
   */
  async function build(p, radio, { size = 10, now = Date.now(), random = Math.random } = {}) {
    const from = seeds(p, 3, now, random);
    if (!from.length) return { tracks: [], seeds: [] };
    const answers = await Promise.allSettled(from.map((t) => radio(t.id)));
    const lists = answers.filter((a) => a.status === "fulfilled").map((a) => a.value);
    if (!lists.length) throw answers[0].reason;

    const liking = affinity(p), blocked = blocker(p.banned);
    const recent = new Set(p.queue.slice(-80).map(songKey));
    const pause = (p.mode === "known" ? 3 : 24) * HOUR;
    const mine = new Map([...p.favs, ...p.lists.flatMap((l) => l.tracks)].map((t) => [t.id, t]));
    Object.values(p.stats).forEach((s) => s.score >= FINISH && mine.set(s.t.id, s.t));

    const pool = new Map();
    const offer = (t, score) => {
      const key = songKey(t), had = pool.get(key);
      // Трек, похожий сразу на несколько любимых, подходит лучше.
      if (had) { had.score += 0.5; if (t.explicit && !had.t.explicit) had.t = t; return; }
      const s = p.stats[t.id], known = mine.has(t.id), like = liking.get(artistKey(t)) || 0;
      if (blocked(t) || recent.has(key) || (s && now - s.last < pause) || t.duration > MAX_SECONDS) return;
      if (p.mode === "new" && known) return;
      score += random() * 0.6 + (s ? Math.min(0, s.score) * 0.5 : 0);
      if (p.mode === "new") score += like > 0 ? -1 : like * 0.3;
      else score += like * (p.mode === "known" ? 0.4 : 0.15);
      pool.set(key, { t, score });
    };
    for (const l of lists) l.forEach((t, i) => offer(t, 1 - (0.5 * i) / l.length));
    if (p.mode !== "new") {
      for (const t of mine.values()) if (p.mode === "known" || random() < 0.15) offer(t, p.mode === "known" ? 1 : 0.6);
    }

    const left = [...pool.values()].sort((a, b) => b.score - a.score).map((e) => e.t);
    const tracks = [], count = new Map(), limit = p.mode === "known" ? 3 : 2;
    let prev = p.queue.length ? artistKey(p.queue.at(-1)) : "";
    while (tracks.length < size && left.length) {
      const ok = (t) => (count.get(artistKey(t)) || 0) < limit;
      // Не ставим одного исполнителя подряд, если есть выбор.
      let i = left.findIndex((t) => ok(t) && artistKey(t) !== prev);
      if (i < 0) i = left.findIndex(ok);
      if (i < 0) break;
      const [t] = left.splice(i, 1);
      prev = artistKey(t); count.set(prev, (count.get(prev) || 0) + 1);
      tracks.push(t);
    }
    return { tracks, seeds: from };
  }

  return { learn, build, affinity, artistKey, songKey };
})();
