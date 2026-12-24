"use strict";
/**
 * Слияние медиатек с разных устройств. Без интерфейса и сети.
 * У каждой записи есть время изменения (`at`), удаления помечаются (`del`).
 * Побеждает более позднее, поэтому порядок обмена не важен: все устройства придут к одному и тому же.
 */
const Sync = (() => {
  const VERSION = 1, KEEP_DELETED = 180 * 24 * 3600e3, MAX_STATS = 2000;
  const empty = () => ({ v: VERSION, favs: {}, lists: {}, tracks: {}, artists: {}, versions: {}, cleared: 0 });

  /** Одинаковая строка для одинаковых данных, как бы ни шли ключи. */
  const canon = (x) => JSON.stringify(x, (_, v) => (v && typeof v === "object" && !Array.isArray(v)
    ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, v[k]])) : v));
  const same = (a, b) => canon(a) === canon(b);

  /** Отмечает в `map`, что появилось, изменилось и исчезло. `items`: [ключ, данные], новые последними. */
  function mark(map, items, now, differs = () => false) {
    let changed = false;
    const present = new Set();
    items.forEach(([key, data], i) => {
      present.add(key);
      const old = map[key];
      if (old && !old.del && !differs(old, data)) return;
      // Разница в миллисекунды сохраняет порядок добавленных разом; время записи не должно идти назад.
      const at = Math.max(now - (items.length - 1 - i), (old?.at || 0) + 1);
      map[key] = { ...(old && !old.del ? old : {}), ...data, at };
      changed = true;
    });
    for (const [key, e] of Object.entries(map)) {
      if (!e.del && !present.has(key)) { map[key] = { at: Math.max(now, e.at + 1), del: true }; changed = true; }
      else if (e.del && now - e.at > KEEP_DELETED) delete map[key];
    }
    return changed;
  }

  /** Переносит текущее состояние плеера в документ. Возвращает true, если что-то изменилось. */
  function stamp(doc, S, now = Date.now()) {
    let changed = mark(doc.favs, [...S.favs].reverse().map((t) => [t.id, { t }]), now);
    // У удалённого плейлиста треки сохраняем пустыми: их история больше не нужна.
    changed = mark(doc.lists, S.lists.map((l) => [l.id, { name: l.name }]), now, (a, b) => a.name !== b.name) || changed;
    for (const l of S.lists) {
      const e = doc.lists[l.id];
      e.tracks ||= {};
      changed = mark(e.tracks, l.tracks.map((t) => [t.id, { t }]), now) || changed;
    }
    changed = mark(doc.tracks, S.banned.tracks.map((t) => [t.id, { t }]), now) || changed;
    changed = mark(doc.artists, S.banned.artists.map((a) => [a, {}]), now) || changed;
    changed = mark(doc.versions, Object.entries(S.versions).map(([id, v]) => [id, { v }]), now, (a, b) => a.v !== b.v) || changed;
    return changed;
  }

  function newer(a, b) {
    if (!a || !b) return a || b;
    if (a.at !== b.at) return a.at > b.at ? a : b;
    if (!a.del !== !b.del) return a.del ? a : b;
    return canon(a) >= canon(b) ? a : b;
  }
  function mergeMap(a = {}, b = {}, pick = newer) {
    const out = {};
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) out[k] = pick(a[k], b[k]);
    return out;
  }
  function mergeList(a, b) {
    const win = newer(a, b);
    if (win.del) return win;
    // Название берём из последнего изменения, а треки объединяем с обоих устройств.
    return { ...win, tracks: mergeMap(a?.tracks, b?.tracks) };
  }

  /** Объединяет два документа. Исходные не меняет. */
  function merge(a, b) {
    if ((b.v || 0) > VERSION || (a.v || 0) > VERSION) throw new Error("На другом устройстве плеер новее. Обновите этот.");
    const cleared = Math.max(a.cleared || 0, b.cleared || 0);
    const stats = mergeMap(a.stats, b.stats, (x, y) => {
      if (!x || !y) return x || y;
      if (x.last !== y.last) return x.last > y.last ? x : y;
      return canon(x) >= canon(y) ? x : y;
    });
    const kept = Object.entries(stats).filter(([, s]) => s.last > cleared)
      .sort(([i, x], [j, y]) => y.last - x.last || (i < j ? -1 : 1)).slice(0, MAX_STATS);
    return {
      v: VERSION, cleared, stats: Object.fromEntries(kept),
      favs: mergeMap(a.favs, b.favs), lists: mergeMap(a.lists, b.lists, mergeList),
      tracks: mergeMap(a.tracks, b.tracks), artists: mergeMap(a.artists, b.artists), versions: mergeMap(a.versions, b.versions),
    };
  }

  /** Собирает из документа данные плеера. */
  function read(doc) {
    const live = (map) => Object.entries(map || {}).filter(([, e]) => !e.del).sort(([i, x], [j, y]) => x.at - y.at || (i < j ? -1 : 1));
    return {
      favs: live(doc.favs).map(([, e]) => e.t).reverse(),
      lists: Object.entries(doc.lists).filter(([, e]) => !e.del).sort(([a], [b]) => a - b || (a < b ? -1 : 1))
        .map(([id, e]) => ({ id, name: e.name, tracks: live(e.tracks).map(([, x]) => x.t) })),
      banned: { tracks: live(doc.tracks).map(([, e]) => e.t), artists: live(doc.artists).map(([k]) => k) },
      versions: Object.fromEntries(live(doc.versions).map(([k, e]) => [k, e.v])),
      stats: doc.stats || {},
    };
  }
  return { empty, stamp, merge, read, same };
})();
