"""Сценарий для tests/ui.sh: управляет плеером через WebKitWebDriver. Снимки экрана остаются в $OUT."""
import base64, functools, http.server, json, os, subprocess, threading, time, urllib.error, urllib.request

D = os.environ["OUT"]
env = dict(os.environ, XDG_DATA_HOME=D + "/data", XDG_CACHE_HOME=D + "/cache", TAURI_AUTOMATION="true", TAURI_WEBVIEW_AUTOMATION="true")
op = urllib.request.build_opener(urllib.request.ProxyHandler({}))
failed = []


def rq(method, path, body=None):
    r = urllib.request.Request("http://127.0.0.1:4599" + path, method=method, data=None if body is None else json.dumps(body).encode(),
                               headers={"Content-Type": "application/json"})
    try:
        return json.load(op.open(r, timeout=20))["value"]
    except urllib.error.HTTPError as e:
        raise SystemExit("Ошибка WebDriver: " + e.read().decode()[:700])


class Files(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Access-Control-Allow-Origin", "*"); super().end_headers()
    def log_message(self, *a): pass


def pixels(path, points):
    """Яркость точек снимка."""
    out = subprocess.run(["magick", path, "-colorspace", "Gray", "-format", " ".join("%%[fx:int(100*p{%d,%d})]" % p for p in points), "info:"], capture_output=True, text=True).stdout
    return [int(x) for x in out.split()]


def check(name, got, want):
    ok = got == want
    print(("ok   " if ok else "СБОЙ ") + name + ("" if ok else f": {got!r}, ожидалось {want!r}"))
    if not ok: failed.append(name)


SETUP = r"""
// Дальше начинаем с чистого листа.
Object.assign(S.wave,{on:false,...PLAIN_WAVE}); S.stats={}; S.sync=Sync.empty(); S.queue=[]; S.index=-1;
window.errs=[]; window.onerror=(m)=>{errs.push(m)}; window.onunhandledrejection=(e)=>{errs.push(String(e.reason))};
invoke('set_uncensored',{on:false}); S.updates=false; S.volume=0; engine.setVolume(); base='http://127.0.0.1:4598/tone.m4a?';
const names=['Ночной город','Сиреневый туман','Последний поезд','Белый шум','Орбита','Полароид','Тихий океан','Неон'];
const art=(i)=>'data:image/svg+xml,'+encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><linearGradient id="a" x2="1" y2="1"><stop stop-color="hsl(${i*47%360} 80% 65%)"/><stop offset="1" stop-color="hsl(${(i*47+70)%360} 70% 25%)"/></linearGradient></defs><rect width="100" height="100" fill="url(#a)"/><circle cx="62" cy="40" r="22" fill="#fff8"/></svg>`);
window.cat=Array.from({length:60},(_,i)=>({id:'r'+i,title:names[i%8],artist:'Артист '+(i%12+1),duration:30,thumb:art(i),explicit:i%3==0,artists:[]}));
for(const t of cat) for(const k of ['','sad']) radios.set(t.id+k, cat);
S.favs=cat.slice(0,6); S.lists=[{id:'1',name:'В дорогу',tracks:cat.slice(3,9)}]; S.results=cat.slice(0,20); save();
"""

# Медиатека, сохранённая версией 1.0.0: обновление не должно ломать ни один экран.
_t = {"id": "r1", "title": "Старая песня", "artist": "Артист", "duration": 200, "thumb": None}
os.makedirs(D + "/data/io.syren.music", exist_ok=True)
with open(D + "/data/io.syren.music/library.json", "w") as f:
    json.dump({"queue": [_t], "index": 0, "repeat": "off", "radio": False, "volume": 0, "favs": [_t], "lists": [{"id": "1", "name": "Старый", "tracks": [_t]}],
               "wave": {"on": True, "mode": "mix", "start": [], "mood": "party", "lang": ""}, "stats": {"r1": {"score": 1, "t": _t, "last": 1}}, "banned": {"tracks": [], "artists": []}, "uncensored": False, "versions": {}}, f)

wd = subprocess.Popen(["WebKitWebDriver", "--port=4599"], env=env)
srv = http.server.ThreadingHTTPServer(("127.0.0.1", 4598), functools.partial(Files, directory=D))
threading.Thread(target=srv.serve_forever, daemon=True).start()
time.sleep(1)
sid = None
try:
    caps = {"webkitgtk:browserOptions": {"binary": os.environ["APP"], "args": []}}
    sid = rq("POST", "/session", {"capabilities": {"alwaysMatch": caps}})["sessionId"]
    P = "/session/" + sid
    js = lambda s: rq("POST", P + "/execute/sync", {"script": s, "args": []})

    def shot(name):
        with open(f"{D}/{name}.png", "wb") as f: f.write(base64.b64decode(rq("GET", P + "/screenshot")))

    time.sleep(2)
    broken = js("""const bad=[]; for (const t of [...Object.keys(views)].filter(t=>t!=='account')) { try { go(t); if (!document.querySelector('#view').children.length) bad.push(t+': пусто'); } catch (e) { bad.push(t+': '+e.message); } }
      try { openPlayer(); openPanel('eq'); openPanel('eq'); closePlayer(); } catch (e) { bad.push('плеер: '+e.message); } return bad""")
    check("данные старой версии открываются", broken, [])
    if broken: raise SystemExit(1)
    check("занятие из старых настроек перенесено", js("return [S.wave.activity, S.wave.mood]"), ["party", ""])
    time.sleep(.8); js(SETUP); time.sleep(1)
    rq("POST", P + "/window/rect", {"width": 390, "height": 800}); time.sleep(1)

    js("go('wave'); document.querySelector('#wave-play').click()"); time.sleep(2)
    # Первый запуск звука в новой сессии бывает долгим.
    for _ in range(12):
        if js("return play.playing"): break
        time.sleep(.5)
    check("волна играет", js("return [S.wave.on, play.playing, S.queue.length]"), [True, True, 10]); shot("wave")
    js("engine.step(1)"); time.sleep(1); js("document.querySelector('#open').click()"); time.sleep(.8); shot("player")
    check("вся очередь в плеере", js("return [document.querySelectorAll('#next-list .track').length===S.queue.length, +document.querySelector('#next-list .on').dataset.i===S.index]"), [True, True])
    js("closePlayer(); S.eq={on:true,preset:'',gains:[0,0,0,0,-12,0,0,0,0,0]}; engine.setSound(); window.an=engine.eq.ctx.createAnalyser(); an.fftSize=4096; an.smoothingTimeConstant=0; const z=engine.eq.ctx.createGain(); z.gain.value=0; const last=engine.eq.bands.at(-1); last.disconnect(); last.connect(an).connect(z).connect(engine.eq.ctx.destination)")
    LEVEL = "const d=new Float32Array(an.frequencyBinCount); an.getFloatFrequencyData(d); return Math.max(...d.slice(30,60))"
    js("S.volume=1; engine.setVolume(); engine.seek(3)"); time.sleep(1.2); low = js(LEVEL)
    js("S.eq.gains=S.eq.gains.map(()=>0); engine.setSound()"); time.sleep(1.2); flat = js(LEVEL); js("S.volume=0; engine.setVolume()"); time.sleep(.6); mute = js(LEVEL)
    print(f"     тон 440 Гц: ровно {flat:.0f} дБ, полоса 500 Гц убрана {low:.0f} дБ, громкость 0: {mute}")
    check("эквалайзер меняет звук", flat - low > 6, True)
    check("громкость действует и с эквалайзером", mute is None or mute < flat - 40, True)
    js("go('eq')"); time.sleep(.6); js("document.querySelectorAll('.presets .chip')[5].click()"); time.sleep(.6); shot("eq")
    check("набор применился", js("return [S.eq.preset, S.eq.on, document.querySelectorAll('.band').length]"), ["hiphop", True, 10])
    js("openPlayer()"); time.sleep(.6); js("document.querySelector('#eq-open').click()"); time.sleep(.6); shot("eq-player")
    check("эквалайзер в плеере", js("return [document.querySelectorAll('#eqpanel .band').length, document.querySelector('#eqpanel .chip.on').textContent, document.querySelector('#cover').offsetWidth]"), [10, "Хип-хоп", 0])
    js("document.querySelector('#eqpanel .band').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowUp',bubbles:true}))")
    check("свой набор", js("return [S.eq.preset, S.eq.gains[0], document.querySelectorAll('#eqpanel .chip.on').length]"), ["", 6.5, 0])
    js("document.querySelector('#eq-open').click(); closePlayer()"); time.sleep(.6); js("go('wave')"); time.sleep(.8); shot("mood")
    IN = """const b=document.querySelector('#wheel'),r=b.getBoundingClientRect(),v=[...b.children].filter(e=>{const q=e.getBoundingClientRect();return q.right>r.left+20&&q.left<r.right-20&&q.bottom>r.top+20&&q.top<r.bottom-20});"""
    check("волна на телефоне: шар, ряд карточек и плеер", js("return [!!document.querySelector('#wave-play'), document.querySelector('#wheel').className, document.querySelector('#bar').offsetHeight>0]"), [True, "flat", True])
    time.sleep(1)
    check("фон из обложки", js("return [document.querySelectorAll('#glow canvas.on').length, +getComputedStyle(document.querySelector('#glow canvas.on')).opacity>0.7]"), [1, True])
    edge = pixels(D + "/mood.png", [(3, 90), (30, 90), (360, 90), (387, 90)])
    check("фон без тёмной каймы", abs(edge[0] - edge[1]) < 15 and abs(edge[2] - edge[3]) < 15 or edge, True)
    check("подписи помещаются в карточки", js("return [...document.querySelectorAll('#wheel button')].filter(b=>{const t=b.querySelector('b');return t.scrollWidth>t.clientWidth+1||t.offsetHeight>40}).map(b=>b.textContent).slice(0,3)"), [])
    check("карточки стоят дугой", js(IN + "const y=v.map(e=>e.getBoundingClientRect()).sort((a,b)=>a.left-b.left).map(r=>r.top);return y[0]>Math.min(...y)+2&&y.at(-1)>Math.min(...y)+2"), True)
    js("window.keep=document.querySelector('#wheel'); cards.spring(cards.pos+3)"); time.sleep(.2)
    js("S.queue.push(cat[40]); draw(); draw()"); mid = js("return [document.querySelector('#wheel')===keep, !!cards.glide]"); time.sleep(2.4)
    check("догрузка очереди не обрывает движение", mid + [js("return !cards.glide && Number.isInteger(cards.pos)")], [True, True, True])
    # Бросок пальцем: ряд должен ехать без рывков и встать ровно на карточку.
    js("""window.log=[]; const box=document.querySelector('#wheel'), r=box.getBoundingClientRect(), y=r.top+80, was=JSON.stringify(S.wave);
      const ev=(t,x)=>box.dispatchEvent(new PointerEvent(t,{bubbles:true,cancelable:true,pointerId:7,button:t==='pointermove'?-1:0,clientX:x,clientY:y}));
      window.start=cards.pos; let raw=cards.pos, last=null; const old=cards.render; cards.render=function(){ log.push([performance.now(),this.pos]); old.call(this); };
      ev('pointerdown',300); let x=300, n=0; const t=setInterval(()=>{ x-=14; ev('pointermove',x); if(++n>9){ clearInterval(t); ev('pointerup',x); box.children[cards.near()].click(); } },16);
      setTimeout(()=>{ cards.render=old; window.clicked=JSON.stringify(S.wave)!==was; },3200);""")
    time.sleep(3.6)
    fling = js("""const n=cards.count, p=log.map(l=>l[1]); for(let i=1;i<p.length;i++){ while(p[i]-p[i-1]>n/2)p[i]-=n; while(p[i]-p[i-1]<-n/2)p[i]+=n; }
      const step=p.slice(1).map((v,i)=>v-p[i]), dt=log.slice(1).map((l,i)=>l[0]-log[i][0]), v=step.map((s,i)=>s/Math.max(8,dt[i]));
      return {far:p.at(-1)-p[0], back:Math.min(...step), whole:Number.isInteger(cards.pos), frames:p.length, clicked, jump:Math.max(...v.slice(12).map((x,i)=>x-(v[11+i]??x)))}""")
    print("     бросок:", fling)
    check("бросок плавный", [fling["far"] > 2, fling["back"] > -0.01, fling["whole"], fling["frames"] > 40, fling["clicked"], fling["jump"] < 0.004], [True, True, True, True, False, True])
    full = js("""let ok=true; for(let i=0;i<60;i++){ cards.pos=i*1.37-20; cards.render(); const r=document.querySelector('#wheel').getBoundingClientRect(), v=[...document.querySelectorAll('#wheel button')].filter(b=>b.style.visibility!=='hidden').map(b=>b.getBoundingClientRect()).sort((a,b)=>a.left-b.left);
      if (v[0].left>r.left||v.at(-1).right<r.right||v.some((q,i)=>i&&q.left-v[i-1].right>12)) ok=false; } cards.pos=0; cards.render(); return ok""")
    check("карточки идут по кругу без пустот", full, True)
    js("[...document.querySelectorAll('#wheel button')].find(b=>b.dataset.key==='sad').click()"); time.sleep(1.2); shot("sad")
    check("настроение включается нажатием", js("return [S.wave.on, S.wave.mood, document.querySelector('#wave h1').textContent, document.querySelector('#wheel .on').dataset.key, S.queue.length>5]"), [True, "sad", "Грустное", "sad", True])
    check("выбранное встаёт в середину", js("const b=document.querySelector('#wheel'),m=b.clientWidth/2;return [...b.querySelectorAll('.on')].some(e=>{const r=e.getBoundingClientRect();return Math.abs((r.left+r.right)/2-m)<12})"), True)
    # Настройка волны
    js("S.queue.push(...cat.slice(41,44)); for(const t of [...cat]) for(const k of ['calm','focus','instrumental','popular','happy','energy']) radios.set(t.id+k, cat); openTune()"); time.sleep(.7)
    tap = lambda name: js(f"[...document.querySelectorAll('#tune button')].find(b=>b.textContent==='{name}').click()")
    tap("Работаю"); tap("Спокойное"); tap("Русский"); time.sleep(.4); shot("tune")
    check("окно настройки помещается", js("const r=document.querySelector('#tune').getBoundingClientRect(),q=[...document.querySelectorAll('#tune .opts button')];return [r.left>=0,r.right<=innerWidth,r.bottom<=innerHeight+1,q.every(b=>b.scrollWidth<=b.clientWidth+1),document.querySelectorAll('#tune .on').length]"), [True, True, True, True, 3])
    REACH = """const b=document.querySelector('#tune .btn.main'),r=b.getBoundingClientRect(),hit=(x,y)=>document.elementFromPoint(x,y)===b;
      const c=document.querySelector('#tune header button:last-child'),q=c.getBoundingClientRect();
      const l=document.querySelector('#tune .lang').lastChild; l.scrollIntoView({block:'nearest'}); const t=l.getBoundingClientRect();
      return hit(r.left+r.width/2,r.top+6)&&hit(r.left+r.width/2,r.bottom-6)&&r.bottom<=innerHeight&&c.contains(document.elementFromPoint(q.left+q.width/2,q.top+q.height/2))&&l.contains(document.elementFromPoint(t.left+t.width/2,t.top+t.height/2))"""
    bad = []
    for w, h in [(390, 800), (360, 600), (600, 500), (1000, 620), (1250, 800)]:
        rq("POST", P + "/window/rect", {"width": w, "height": h}); time.sleep(.5)
        if not js(REACH): bad.append(js("return innerWidth+'x'+innerHeight"))
        if w in (360, 1250): shot(f"tune-{w}")
    check("в окне настройки всё можно нажать", bad, [])
    rq("POST", P + "/window/rect", {"width": 390, "height": 800}); time.sleep(.6)
    was = js("return current().id"); js("tune.close()"); time.sleep(.6)
    check("настройка меняет только следующее", js(f"return [current().id==='{was}', S.wave.activity, S.wave.mood, S.wave.lang, S.wave.on, S.queue.length>S.index+1, document.querySelector('#wave p').textContent]"), [True, "focus", "calm", "ru", True, True, "Работаю · Спокойное · Русский"])
    js("openTune()"); time.sleep(.4); js("document.querySelector('#tune header button').click()"); tap("Популярное"); tap("Слушать"); time.sleep(1.2)
    check("«Слушать» включает новую волну", js("return [tune.open, S.wave.mode, S.wave.activity, S.wave.lang, S.wave.on, waveKey(), document.querySelector('#wave h1').textContent]"), [False, "popular", "", "", True, "popular", "Популярное"])
    # Плейлисты YouTube
    js("""S.playlists=[{id:'VLPL1',title:'Русский рок',subtitle:'Кто-то • 9 млн просмотров',thumb:cat[3].thumb,round:false}]; S.find='playlists'; go('search')"""); time.sleep(.6); shot("playlists")
    check("вкладки поиска в одну строку", js("return new Set([...document.querySelectorAll('.kinds .chip')].map(c=>c.offsetTop)).size"), 1)
    js("""pageCache.set('VLPL1',{title:'Русский рок',subtitle:'Плейлист • 326 треков',thumb:cat[3].thumb,round:false,artists:[],tracks:cat.slice(0,20),all:null,sections:[],next:null}); document.querySelector('#view .track .now').click()"""); time.sleep(.7); shot("playlist")
    n = js("return S.lists.length"); js("[...document.querySelectorAll('#view .btn')].find(b=>b.textContent==='Сохранить к себе').click()"); time.sleep(.4)
    check("плейлист сохраняется к себе", js("return [S.lists.length, S.lists.at(-1).name, S.lists.at(-1).tracks.length]"), [n + 1, "Русский рок", 20])
    js("S.lists.pop(); save(); S.query='https://www.youtube.com/playlist?list=PL1'; S.pages=[]; find()"); time.sleep(.5)
    check("ссылка открывает плейлист", js("return S.pages.at(-1)?.id"), "VLPL1")
    js("S.find='songs'; S.query=''; go('wave')"); time.sleep(.5)
    # На широком экране остаётся вертикальная дуга.
    rq("POST", P + "/window/rect", {"width": 1250, "height": 800}); time.sleep(.8)
    js("openPlayer(); openPanel('eq')"); time.sleep(.7); shot("eq-wide")
    check("наборы эквалайзера на ПК видны целиком", js("const p=document.querySelector('#eqpanel').getBoundingClientRect();return [...document.querySelectorAll('#eqpanel .chip')].every(c=>{const r=c.getBoundingClientRect();return r.left>=p.left-1&&r.right<=p.right+1})"), True)
    js("closePlayer()"); time.sleep(.8)
    js("document.querySelector('#eq-open').click()"); time.sleep(.6); one = js("return [document.querySelector('#bar').className, document.querySelectorAll('#eqpanel .band').length]")
    js("document.querySelector('#close').click()"); time.sleep(.8); two = js("return [document.querySelector('#bar').className, document.querySelector('#eq-open').className]")
    js("document.querySelector('#words').click()"); time.sleep(.6); js("document.querySelector('#close').click()"); time.sleep(.8); three = js("return [document.querySelector('#words').className, words.on]")
    check("свёрнутый плеер не помнит открытую панель", [one, two, three], [["full panel", 10], ["", ""], ["", False]])
    check("на ПК вертикальная дуга", js(IN + "const x=v.map(e=>e.getBoundingClientRect().left);return [b.className, x[0]>Math.min(...x)+5]"), ["", True])
    spin = [js(f"document.querySelector('#wheel').scrollTop+={d}; return 1") and (time.sleep(.35) or js(IN + "return v.length>=3")) for d in (1500, 1500, 1500, -1500, -1500, -1500, -1500, -1500)]
    check("дуга крутится по кругу", all(spin), True)
    rq("POST", P + "/window/rect", {"width": 390, "height": 800}); time.sleep(.8)
    js("openPlayer()"); time.sleep(.6)
    js("engine.seek(20)"); time.sleep(.5); i = js("return S.index")
    time.sleep(6.3); mid = js("return [S.index, !!engine.fading, !engine.old.paused, !engine.a.paused, engine.old.currentTime>25, engine.a.currentTime<4]")
    check("переход накладывает треки", mid, [i + 1, True, True, True, True, True])
    time.sleep(5); check("после перехода играет один", js("return [S.index, !!engine.fading, engine.old.paused, !engine.a.paused]"), [i + 1, False, True, True])
    n = js("return S.queue.length"); js("const l=document.querySelector('#next-list'); l.scrollTop=l.scrollHeight"); time.sleep(1)
    check("очередь растёт при прокрутке", js(f"return S.queue.length>{n} && document.querySelectorAll('#next-list .track').length===S.queue.length"), True)
    js("""words.cache.set(current().id,{synced:true,exact:true,lines:['Первая строка','Вторая строка','Третья строка','Четвёртая строка','Пятая строка','Шестая строка','Седьмая строка'].map((text,i)=>({at:i*3,text}))});
      engine.seek(9.2); document.querySelector('#words').click()"""); time.sleep(1.2); shot("lyrics")
    check("поётся нужная строка", js("return document.querySelector('#lyrics p.on').textContent"), "Четвёртая строка")
    js("document.querySelectorAll('#lyrics p')[1].click()"); time.sleep(.6)
    check("нажатие на строку перематывает", js("return [document.querySelector('#lyrics p.on').textContent, play.pos>=3&&play.pos<5]"), ["Вторая строка", True])
    js("words.touched=0; engine.toggle(); engine.seek(4); clock={pos:4,at:performance.now()}; document.querySelector('#later').click(); document.querySelector('#later').click(); document.querySelector('#later').click()"); time.sleep(.5)
    check("сдвиг строк", js("return [document.querySelector('#lyrics p.on').textContent, document.querySelector('#shift span').textContent]"), ["Первая строка", "+1.5 с"])
    js("document.querySelectorAll('#lyrics p')[2].textContent='Очень длинная строка песни, которая обязательно займёт на телефоне несколько строчек подряд'; words.now=-2; engine.seek(8); clock={pos:8,at:performance.now()}"); time.sleep(.9); shot("lyrics-long")
    check("строка не обрезается", js("const b=document.querySelector('#lyrics').getBoundingClientRect();return [...document.querySelectorAll('#lyrics p')].every(p=>{const r=document.createRange();r.selectNodeContents(p);const x=r.getBoundingClientRect();return x.left>=b.left+8&&x.right<=b.right-8})"), True)
    js("engine.toggle(); document.querySelector('#words').click()")
    check("громкость выравнивается", js("return [gainFor(0),gainFor(6),gainFor(-4),gainFor(-20)].map(x=>+x.toFixed(2)).join()"), "0.63,0.32,1,1")
    js("closePlayer()"); time.sleep(.8); js("go('more')"); time.sleep(.5); shot("mini")
    check("кнопки свёрнутого плеера", js("return [...document.querySelectorAll('#bar button')].filter(b=>b.offsetWidth).map(b=>b.id).join()"), "open,prev,play,next,fav")
    for tab in ("search", "more"): js(f"go('{tab}')"); time.sleep(.7); shot(tab)
    OVERLAP = """const v=[...document.querySelectorAll('#bar button,#bar input,#bar .time,#bar #cover,#bar #lyrics')].filter(e=>e.offsetWidth&&!e.closest('#next-list')&&!e.closest('#shift')&&e.id!=='open'&&e.id!=='close');
      const r=v.map(e=>[e.id||e.className,e.getBoundingClientRect()]),bad=[];
      for(let i=0;i<r.length;i++)for(let j=i+1;j<r.length;j++){const a=r[i][1],b=r[j][1];if(Math.min(a.right,b.right)-Math.max(a.left,b.left)>1&&Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top)>1)bad.push(r[i][0]+'/'+r[j][0])}
      return bad.join()"""
    bad = []
    for w, h in [(1250, 800), (1190, 700), (1170, 640), (1000, 800), (910, 560), (890, 700), (725, 600), (600, 500), (360, 600)]:
        rq("POST", P + "/window/rect", {"width": w, "height": h}); time.sleep(.45)
        real = js("return innerWidth+'x'+innerHeight"); o = js(OVERLAP)
        if o: bad.append(f"{real} свёрнут: {o}")
        js("document.querySelector('#bar').classList.add('full')"); time.sleep(.1); o = js(OVERLAP); js("document.querySelector('#bar').classList.remove('full')")
        if o: bad.append(f"{real} развёрнут: {o}")
        js("go('wave')"); time.sleep(.25)
        o = js("""const q=s=>document.querySelector(s),rc=s=>q(s).getBoundingClientRect(),low=q('#bar').offsetHeight?rc('#bar').top:narrow.matches?rc('#nav').top:innerHeight,w=rc('#wheel');
          if (w.bottom>low+30) return 'настройки волны под панелью'; if (q('#wheel').clientHeight<110) return 'настройки волны сжаты';
          const p=q('#wave p'),end=(p.offsetHeight?p:q('#wave h1')).getBoundingClientRect().bottom; return narrow.matches&&end>w.top+2?'текст волны наезжает на карточки':rc('#wave-play').top<0?'шар обрезан':''""")
        if o: bad.append(f"{real}: {o}")
        if w in (1250, 600, 360): shot(f"wave-{w}")
        if w == 1000: shot("middle")
    check("кнопки не наезжают друг на друга", bad, [])
    rq("POST", P + "/window/rect", {"width": 390, "height": 800}); time.sleep(.6)
    js("go('lists'); S.list='1'; draw()")
    check("кнопка «Назад»", js("return [1,2,3,4].map(()=>[goBack(),S.tab].join())"), ["true,lists", "true,more", "true,wave", "false,wave"])
    time.sleep(.8)

    check("медиатека размечена для синхронизации", js("return [Object.keys(S.sync.favs).length, Object.values(S.sync.lists).filter(l=>!l.del).length]"), [6, 1])
    js("go('settings')"); time.sleep(.6); js("document.querySelector('#view').scrollTop=230"); shot("sync-off")
    js("""const o={favs:[cat[20],...S.favs.slice(1)],lists:[...S.lists,{id:'2',name:'С телефона',tracks:[cat[7]]}],banned:{tracks:[],artists:['артист 9']},versions:{},stats:{}};
      const d=JSON.parse(JSON.stringify(S.sync)); Sync.stamp(d,o,Date.now()+50); d.stats={r9:{t:cat[9],score:3,last:Date.now()}};
      cloud.on=true; cloud.at=Date.now(); go('lists'); takeDoc(Sync.merge(localDoc(),JSON.parse(JSON.stringify(d))));""")
    time.sleep(.8)
    check("данные с другого устройства применились", js("return [S.favs.map(t=>t.id).join(),S.lists.map(l=>l.name).join(),S.banned.artists.join(),S.stats.r9.score,document.querySelector('#view').innerText.includes('С телефона'),Sync.stamp(S.sync,S)]"),
          ["r20,r1,r2,r3,r4,r5", "В дорогу,С телефона", "артист 9", 3, True, False])
    js("clearTimeout(cloud.timer); go('settings')"); time.sleep(.6); js("document.querySelector('#view').scrollTop=230"); shot("sync-on")
    js("document.querySelector('#cache').scrollIntoView({block:'center'})"); time.sleep(.4); shot("cache")
    js("document.querySelector('#cache').children[1].click()"); time.sleep(.4)
    check("размер памяти меняется", js("return [S.cacheMb, document.querySelector('#cache .on').textContent, document.querySelector('#cache').nextSibling.textContent.startsWith('Пока пусто')]"), [500, "500 МБ", True])
    js("syncNow()"); time.sleep(1)
    check("без входа — понятная ошибка", js("return [cloud.error,cloud.busy,cloud.on]"), ["Google Диск не подключён", False, False])
    js("upd.found={version:'9.0.0',notes:'Стало лучше'}; go('settings'); document.querySelector('#view').scrollTop=0"); time.sleep(.6); shot("update")
    check("новая версия показана первой", js("return document.querySelector('#view h1').innerText"), "Обновления")
    js("upd.found=null")
    with open(D + "/data/io.syren.music/library.json") as f: saved = json.load(f)
    check("сохранено на диск", [len(saved["favs"]), "sync" in saved], [6, True])
    check("нет ошибок JS", js("return errs"), [])
finally:
    if sid:
        try: rq("DELETE", "/session/" + sid)
        except BaseException as e: print("закрытие:", e)
    wd.terminate()
raise SystemExit(1 if failed else 0)
