// Проверка подбора: gjs tests/wave.js (из корня проекта)
const { GLib } = imports.gi;
const src = new TextDecoder().decode(GLib.file_get_contents("ui/wave.js")[1]);
const Wave = new Function(src + "; return Wave;")();
let bad = 0;
const check = (name, ok) => { if (!ok) bad++; print((ok ? "ok   " : "СБОЙ ") + name); };
let x = 7; const random = () => (x = (x * 16807) % 2147483647) / 2147483647;
const T = (id, artist, title = "песня " + id) => ({ id, artist, title, duration: 200 });
const base = () => ({ favs: [], lists: [], stats: {}, banned: { tracks: [], artists: [] }, start: [], mode: "mix", queue: [] });
const catalog = Array.from({ length: 40 }, (_, i) => T("r" + i, "Артист" + (i % 8)));
const radio = async () => catalog;
const now = 1e12, opt = { now, random };
const share = async (p, artist, n = 200) => {
  let k = 0;
  for (let i = 0; i < n; i++) k += (await Wave.build(p, radio, { ...opt, size: 5 })).tracks.filter((t) => t.artist === artist).length;
  return k / n;
};
async function main() {
  let r = await Wave.build(base(), radio, opt);
  check("без вкусов волна пуста", r.tracks.length === 0);
  const p = { ...base(), favs: [T("f", "Любимый")] };
  r = await Wave.build(p, radio, opt);
  check("полная порция без повторов", r.tracks.length === 10 && new Set(r.tracks.map((t) => t.id)).size === 10);
  check("исполнители не идут подряд", r.tracks.every((t, i) => !i || t.artist !== r.tracks[i - 1].artist));

  const stats = {};
  Wave.learn(stats, T("a", "А"), "finish", now); Wave.learn(stats, T("b", "Б"), "skip", now);
  check("пропуск в 10 раз слабее дослушивания", stats.a.score === 1 && Math.abs(stats.b.score + 0.1) < 1e-9);
  for (let i = 0; i < 50; i++) Wave.learn(stats, T("b", "Б"), "skip", now);
  check("пропуски не опускают ниже -1", Math.abs(stats.b.score + 1) < 1e-9);

  const neutral = await share(p, "Артист1");
  const s1 = {}; Wave.learn(s1, T("z", "Артист1"), "skip", now - 1e9);
  const skipped = await share({ ...p, stats: s1 }, "Артист1");
  const disliked = await share({ ...p, banned: { tracks: [T("z", "Артист1")], artists: [] } }, "Артист1");
  print(`     доля исполнителя: обычно ${neutral}, после пропуска ${skipped}, после дизлайка ${disliked}`);
  check("дизлайк бьёт намного сильнее пропуска", neutral - disliked > 3 * Math.abs(neutral - skipped));

  r = await Wave.build({ ...p, banned: { tracks: [catalog[0]], artists: ["артист2"] } }, radio, { ...opt, size: 40 });
  check("скрытое не возвращается", !r.tracks.some((t) => t.id === "r0" || t.artist === "Артист2"));
  r = await Wave.build({ ...p, favs: [catalog[3], catalog[4]], mode: "new" }, radio, { ...opt, size: 40 });
  check("«Незнакомое» без своих треков", !r.tracks.some((t) => ["r3", "r4"].includes(t.id)));
  r = await Wave.build({ ...p, queue: catalog.slice(0, 20) }, radio, { ...opt, size: 40 });
  check("нет повторов из очереди", !r.tracks.some((t) => t.id[0] === "r" && +t.id.slice(1) < 20));
  // Настроение и язык
  const tags = (of) => async (ids) => Object.fromEntries(ids.map((id) => [id, of(id)]).filter((e) => e[1]));
  const n = (id) => +id.slice(1);
  const asked = []; await Wave.build({ ...p, mood: "sad" }, async (id, kind) => { asked.push(kind); return catalog; }, opt);
  check("настроение уходит в радио", asked.length && asked.every((k) => k === "sad"));
  // Каждую песню проверяем: радио «грустного» присылает и весёлое
  const third = tags((id) => (id[0] === "f" || n(id) % 3 ? ["party", "words"] : ["sad", "words"]));
  r = await Wave.build({ ...p, mood: "sad" }, radio, { ...opt, size: 10 }, third);
  check("в грустном только грустное", r.tracks.length >= 8 && r.tracks.every((t) => n(t.id) % 3 === 0));
  r = await Wave.build({ ...p, favs: [T("f1", "А"), T("f2", "Б"), T("f3", "В"), T("f4", "Г")], mood: "sad" }, radio, opt, tags((id) => (id === "f3" ? ["sad"] : ["party"])));
  check("отталкиваемся от своей грустной песни", r.seeds[0].id === "f3" && r.tracks.some((t) => t.id === "f3") && !r.tracks.some((t) => ["f1", "f2", "f4"].includes(t.id)));
  // Подходящих мало: следующие радио — от уже найденных
  const hops = []; r = await Wave.build({ ...p, mood: "sad" }, async (id) => { hops.push(id); return id === "f" ? catalog.slice(0, 9) : catalog.slice(9); }, { ...opt, size: 6 }, third);
  check("ищет дальше от подошедшего", hops[0] === "f" && hops.length > 1 && hops.slice(1).every((id) => n(id) % 3 === 0) && r.tracks.length === 6);
  r = await Wave.build({ ...p, lang: "none" }, radio, { ...opt, size: 10 }, tags((id) => [["focus", "words"], ["focus", "wordless"], ["wordless"], ["instrumental", "sad", "wordless"]][n(id) % 4]));
  check("без слов: песни с текстом и сомнительные отсеяны", r.tracks.length === 4 && r.tracks.every((t) => n(t.id) % 4 === 1));
  r = await Wave.build({ ...p, mood: "sad" }, radio, opt);
  check("признаки недоступны — волна всё равно играет", r.tracks.length === 3);
  const gone = [T("x1", "А"), T("x2", "Б"), T("x3", "В"), T("x4", "Г"), T("f", "Д")];
  r = await Wave.build({ ...p, favs: gone, mood: "sad" }, async (id) => (id === "f" ? catalog : []), opt, tags((id) => (id[0] === "x" ? null : id === "f" ? ["party"] : ["sad"])));
  check("удалённые песни не ведут волну", r.seeds[0].id === "f" && r.tracks.length === 3);
  r = await Wave.build({ ...p, favs: gone, mood: "sad" }, async (id) => (id === "f" ? catalog : []), opt, tags((id) => (id === "f" ? ["party"] : ["sad"])));
  check("радио пустые — пробует остальные песни", r.tracks.length === 3);
  let checks = 0; await Wave.build({ ...p, mood: "sad" }, async () => Array.from({ length: 50 }, (_, i) => T("q" + Math.floor(random() * 1e9), "Кто" + i)), opt, async (ids) => { checks += ids.length; return tags(() => ["party"])(ids); });
  check("число проверок ограничено", checks > 0 && checks <= 90);
  const two = [...catalog, ...Array.from({ length: 20 }, (_, i) => T("e" + i, "Band" + (i % 7), "song " + i))];
  const both = async () => two;
  r = await Wave.build({ ...p, lang: "other" }, both, opt);
  check("только зарубежное", r.tracks.length === 10 && r.tracks.every((t) => t.id[0] === "e"));
  r = await Wave.build({ ...p, lang: "ru" }, both, { ...opt, size: 30 });
  check("только русское" + (r.tracks.some((t) => t.id === "f") ? " (и своя песня)" : ""), r.tracks.length > 5 && r.tracks.every((t) => /[а-я]/i.test(t.title)));
  const junk = [T("j1", "Кто-то", "Песня (Slowed + Reverb)"), T("j2", "Кто-то ещё", "Хит Remix"), { ...T("j3", "Канал"), ugc: true }, T("j4", "Новый", "Песня")];
  r = await Wave.build(p, async () => junk, opt);
  check("переделки и самоделки отсеяны", r.tracks.filter((t) => t.id[0] === "j").map((t) => t.id).join() === "j4");

  // Занятие, настроение и музыка без слов вместе
  const heard = async (x) => { const kinds = []; const out = await Wave.build({ ...p, favs: [T("f", "А"), T("g", "Б"), T("h", "В")], ...x }, async (id, kind) => { kinds.push(kind); return kind === "calm" ? catalog.slice(0, 5) : catalog; }, { ...opt, size: 10 }); return { kinds, out }; };
  let h = await heard({ activity: "focus", mood: "calm" });
  check("занятие и настроение сочетаются", h.kinds.includes("focus") && h.kinds.includes("calm") && h.out.tracks.length === 10);
  h = await heard({ lang: "none", mood: "calm" });
  check("без слов: только инструментальное, настроение подсказывает", h.kinds.filter((k) => k === "instrumental").length === 3 && h.kinds.includes("calm")
    && h.out.tracks.slice(0, 4).filter((t) => +t.id.slice(1) < 5).length >= 2);
  h = await heard({ mode: "popular" });
  check("популярное", h.kinds.every((k) => k === "popular"));

  // Волна по исполнителю
  r = await Wave.build({ ...base(), around: { name: "x", tracks: [T("s1", "Икс")] } }, radio, opt);
  check("волна по исполнителю без истории", r.seeds[0].id === "s1" && r.tracks.length === 10);

  // Время суток: утреннее чаще ведёт волну утром
  const at = (h) => new Date(2026, 5, 1, h).getTime(), st = {};
  for (let i = 0; i < 3; i++) { Wave.learn(st, T("m", "Утро"), "finish", at(8) - i * 864e5); Wave.learn(st, T("v", "Вечер"), "finish", at(20) - i * 864e5); }
  const lead = async (h) => { let k = 0; for (let i = 0; i < 300; i++) k += (await Wave.build({ ...base(), stats: st }, radio, { ...opt, now: at(h) + 864e5 })).seeds[0].id === "m"; return k / 300; };
  const morning = await lead(8), evening = await lead(20);
  print(`     утренний трек первым: утром ${morning.toFixed(2)}, вечером ${evening.toFixed(2)}`);
  check("время суток учитывается", morning > evening + 0.15);

  // Подстройка на ходу
  const ses = Wave.session(), many = { ...base(), favs: [T("f1", "Один"), T("f2", "Два"), T("f3", "Три"), T("f4", "Четыре"), T("f5", "Пять")], session: ses };
  await Wave.build(many, radio, opt);
  ses.from.set("x1", "f1"); ses.from.set("x2", "f1"); ses.from.set("x3", "f1");
  const turns = ["x1", "x2", "x3"].map((id) => Wave.react(ses, T(id, "А"), "skip"));
  check("три пропуска подряд меняют направление", turns.join() === "false,false,true" && ses.trust.get("f1") < 0.25);
  Wave.react(ses, T("hot", "Горячий"), "finish");
  let hot = 0; for (let i = 0; i < 200; i++) hot += (await Wave.build(many, radio, opt)).seeds.some((t) => t.id === "hot");
  check("понравившееся сейчас ведёт волну", hot / 200 > 0.6);

  // Разное не замыкается на знакомых исполнителях
  const fans = { ...base(), favs: Array.from({ length: 4 }, (_, i) => T("k" + i, "Артист" + i)) };
  const wide = Array.from({ length: 80 }, (_, i) => T("w" + i, i % 2 ? "Артист" + (i % 8) : "Новичок" + i));
  r = await Wave.build(fans, async () => wide, opt);
  check("в «Разном» есть новые исполнители", r.tracks.filter((t) => !fans.favs.some((f) => f.artist === t.artist)).length >= 4);
  const old = {}; Wave.learn(old, T("o", "Давний"), "finish", now - 200 * 864e5); Wave.learn(old, T("n", "Недавний"), "finish", now - 864e5);
  const af = Wave.affinity({ ...base(), stats: old }, now);
  check("старые вкусы слабеют, но не исчезают", af.get("давний") > 0.2 && af.get("давний") < af.get("недавний") / 2);
  let err; try { await Wave.build(p, async () => { throw "нет сети"; }, opt); } catch (e) { err = e; }
  check("ошибка сети видна", err === "нет сети");
}
const loop = GLib.MainLoop.new(null, false);
main().catch((e) => { bad++; print("СБОЙ " + e + "\n" + e.stack); }).finally(() => loop.quit());
loop.run();
imports.system.exit(bad ? 1 : 0);
