"use strict";

const langKey="forgeglimpse.language";
let language=/^ru\b/i.test(navigator.language)?"ru":"en";
try {
  const saved=localStorage.getItem(langKey);
  if(saved==="en"||saved==="ru")language=saved;
} catch { /* Browser storage is optional. */ }
const override=new URLSearchParams(location.search).get("lang");
if(override==="en"||override==="ru")language=override;
document.documentElement.lang=language;
const t=(en,ru)=>language==="ru"?ru:en;
const locale=t("en-US","ru-RU");
const main = document.querySelector("main");
const refreshButton = document.querySelector("#refresh");
const notice = document.querySelector("#notice");
const nav = document.querySelector("nav");
const langPicker=document.querySelector("#language");
langPicker.value=language;
function switchLanguage(e){
  const choice=e.target.value;
  const next=new URL(location.href);
  try{
    localStorage.setItem(langKey,choice);
    next.searchParams.delete("lang");
  } catch {next.searchParams.set("lang",choice)}
  e.target.value=language;
  if(next.href===location.href)location.reload();
  else location.replace(next.href);
}
langPicker.onchange=switchLanguage;
refreshButton.title=t("Refresh","Обновить данные");
refreshButton.setAttribute("aria-label",refreshButton.title);
nav.setAttribute("aria-label",t("Main navigation","Основные разделы"));
document.querySelector(".skip").textContent=t("Skip to content","К содержимому");
main.firstElementChild.textContent=t("Loading projects…","Загружаем проекты…");
document.querySelector("footer span").textContent="ForgeGlimpse · "+t("Moscow time · A dash means no data yet","Время московское · Прочерк означает, что данных пока нет");
document.querySelector("footer a").textContent=t("Source code","Исходный код")+" · AGPL-3.0";
const tabs = {
  projects: t("Projects","Проекты"), watch: t("Watchlist","Наблюдение"), compare: t("Compare","Сравнение"),
  clusters: t("Clusters","Кластеры"), settings: t("Settings","Настройки")
};
const paths = {
  projects:"M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  watch:"M6 3h12v18l-6-4-6 4z",
  compare:"M8 4H3v16h5M16 4h5v16h-5M12 2v20",
  clusters:"M10 5a2 2 0 1 0 4 0 2 2 0 1 0-4 0M3 18a2 2 0 1 0 4 0 2 2 0 1 0-4 0M17 18a2 2 0 1 0 4 0 2 2 0 1 0-4 0M11 7l-5 9M13 7l5 9M7 18h10",
  settings:"M3 7h5m4 0h9M3 17h10m4 0h4M8 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M13 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0",
  search:"M17 17l5 5M3 10.5a7.5 7.5 0 1 0 15 0a7.5 7.5 0 1 0-15 0",
  clock:"M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0M12 6v6l4 2",
  arrow:"M5 19L19 5M5 5h14v14",
  source:"M2 6l10-4 10 4-10 4zM2 12l10 4 10-4M2 18l10 4 10-4"
};
const sources = {github:"GitHub",gitlab:"GitLab",codeberg:"Codeberg",huggingface:"Hugging Face",crates:"crates.io",pypi:"PyPI",npm:"npm",dockerhub:"Docker Hub",hn:"Hacker News",reddit:"Reddit",rss:"RSS"};
const statuses = {interrupted:t("Interrupted","Прервано"),ok:t("Ready","Успешно"),running:t("In progress","В работе"),partial:t("Partial","Частично"),failed:t("Failed","Ошибка"),unavailable:t("Unavailable","Недоступен")};
const metrics = {
  novelty:[t("Novelty","Новизна"),15],growth:[t("Growth rate","Скорость роста"),15],health:[t("Health","Качество"),15],
  activity:[t("Activity","Активность"),10],docs:[t("Documentation","Документация"),10],utility:[t("Utility","Польза"),10],
  profile:[t("Profiles","Профили"),10],commercial:[t("Commercial potential","Коммерческий потенциал"),10],community:[t("Community","Сообщество"),5]
};
const formatter = new Intl.DateTimeFormat(locale,{timeZone:"Europe/Moscow",dateStyle:"short",timeStyle:"short"});
const number = new Intl.NumberFormat(locale,{maximumFractionDigits:3});
const num = x => Number.isFinite(x) ? number.format(x) : "—";
const delta = x => (x>0?"+":"")+num(x);
const date = t => t && Number.isFinite(Date.parse(t)) ? formatter.format(new Date(t)) : "—";
const srcName = k => Object.hasOwn(sources,k) ? sources[k] : k;
const profileName = id => state.profiles.find(x=>x.id===id)?.title || id;
const profileList = p => p.matches.map(profileName).join(", ") || t("No matches","Нет совпадений");
const unique = arr => [...new Set(arr.filter(Boolean))].sort((a,b)=>a.localeCompare(b,locale));
const selected = new Set();
const filters = {};
let state, byId, page=0, revision=0, noticeTimer, firstScanTimer, busy=false;
const pageSize=25;
const route = () => location.hash.slice(1).split("/")[0] || "projects";

// All upstream strings become text nodes. Only absolute HTTPS links leave the app.
function el(tag,cls,...children) {
  const node=document.createElement(tag);
  if(cls) node.className=cls;
  for(const child of children.flat()) if(child!=null) node.append(child);
  return node;
}
function svg(tag,attrs) {
  const node=document.createElementNS("http://www.w3.org/2000/svg",tag);
  for(const [k,v] of Object.entries(attrs)) node.setAttribute(k,v);
  return node;
}
function icon(id) {
  const x=svg("svg",{viewBox:"0 0 24 24","aria-hidden":"true",class:"small-icon "+(id==="watch"?"bookmark":"")});
  x.append(svg("path",{d:paths[id]}));
  return x;
}
function link(href,caption,cls) {
  const a=el("a",cls,caption);
  if(href.startsWith("#")) a.href=href;
  else {
    let url;
    try{url=new URL(href)}catch{return el("span","muted",caption)}
    if(url.protocol!=="https:"||url.username||url.password) return el("span","muted",caption);
    a.href=url.href;a.target="_blank";a.rel="noreferrer noopener";
  }
  return a;
}
function button(label,fn,cls,title) {
  const b=el("button",cls,label);b.type="button";b.onclick=fn;
  if(title){b.title=title;b.setAttribute("aria-label",title)}
  return b;
}
function input(type,value) {const x=el("input");x.type=type;x.value=value??"";return x}
function checkbox(checked,title,fn) {
  const x=input("checkbox","");x.checked=checked;x.title=title;x.setAttribute("aria-label",title);
  x.onchange=()=>fn(x.checked,x); return x;
}
function select(entries,val) {
  const s=el("select");
  for(const [k,v] of entries)s.add(new Option(v,k));
  s.value=val;
  if(s.selectedIndex===-1)s.selectedIndex=0;
  return s;
}
function badge(text,tone="") {return el("span","badge "+tone,text)}
function status(s) {return badge(statuses[s]||s,s==="ok"?"good":s==="running"?"info":s==="partial"?"warn":"bad")}
const categories=new Map(Object.entries({
  "небезопасный":"Unsafe", "не подходит":"Not a fit", "дубликат":"Duplicate",
  "заброшенный":"Abandoned", "хайп без подтверждённой ценности":"Unproven hype",
  "интересный, но сырой":"Early stage", "срочно проверить":"Review now",
  "коммерчески интересный":"Commercial potential", "перспективный":"Promising",
  "полезный инструмент":"Useful tool", "наблюдать":"Monitor"
}));
const categoryName=c=>t(categories.get(c)||c,c);
const reportNote=()=>el("p","hint gap","The original scoring report, including risks and recommendations, is in Russian.");
function category(p) {
  const c=p.score.category;
  return badge(categoryName(c),/небезопас|заброшен/.test(c)?"bad":/сырой|хайп/.test(c)?"warn":/полезный|перспективный|коммерчески|срочно/.test(c)?"good":c==="наблюдать"?"info":"");
}
function score(p) {
  const meter=el("meter");meter.max=100;meter.value=p.score.total;meter.setAttribute("aria-label",t("Total score","Итоговая оценка"));
  return el("div","score",num(p.score.total),el("span","muted"," / 100"),meter);
}
function show(message,error=false) {
  notice.className=error?"bad":"";
  notice.textContent=message;notice.hidden=false;
  clearTimeout(noticeTimer);noticeTimer=setTimeout(()=>notice.hidden=true,error?8000:3200);
}
async function api(path,body,token="") {
  const options={signal:AbortSignal.timeout(path==="profile-draft"?16*60*1000:30000)};
  if(body) Object.assign(options,{method:"POST",headers:{"Content-Type":"application/json","X-ForgeGlimpse":"1"},body:JSON.stringify(body)});
  if(token){options.headers.Authorization="Bearer "+token;options.redirect="error"}
  const r=await fetch("/api/"+path,options);
  if(!r.ok) throw Error(t("Error ","Ошибка ")+r.status+" · "+(await r.text()).slice(0,200));
  return r.json();
}
function failure(e) {
  main.replaceChildren(el("div","empty",el("p","bad",t("Could not load data. ","Не удалось получить данные. ")+e.message),button(t("Try again","Повторить"),()=>reload())));
}
async function reload(expectedRevision) {
  refreshButton.disabled=true;
  try{
    const next=await api("state");
    if(expectedRevision!==undefined&&revision!==expectedRevision)return;
    state=next;
    document.querySelector("footer a").textContent=t("Source code","Исходный код")+" · v"+state.version+" · AGPL-3.0";
    byId=new Map(state.projects.map(p=>[p.id,p]));
    for(const id of selected) if(!byId.has(id))selected.delete(id);
    await render();
  }catch(e){if(expectedRevision===undefined||revision===expectedRevision)failure(e)}
  finally{refreshButton.disabled=false}
}
async function change(path,body,message,btn) {
  if(busy)return;
  busy=true;btn.disabled=true;
  try{
    await api(path,body);
    if(path==="settings"){
      dirty=false;
      filters.projects=filters.watch=null;
      if(!state.setup_complete)history.replaceState(null,"","#projects");
    }
    await reload();
    show(message);
  }catch(e){show(t("Could not save changes. ","Изменения не сохранены. ")+e.message,true)}
  finally{btn.disabled=false;busy=false}
}
function watch(p,full=false) {
  const label=p.watched?t("Remove from watchlist","Убрать из наблюдения"):t("Watch","Наблюдать");
  const b=button([icon("watch"),full?label:null],()=>change("watch",{id:p.id,add:!p.watched},p.watched?t("Removed from watchlist","Наблюдение снято"):t("Added to watchlist","Проект добавлен в наблюдение"),b),(full?"":"icon")+(p.watched?" active":""),label);
  b.setAttribute("aria-pressed",String(p.watched));return b;
}
function updateNav() {
  nav.replaceChildren();
  for(const [id,title] of Object.entries(tabs)){
    const a=link("#"+id,[icon(id),title]);
    const count=id==="compare"?selected.size:id==="watch"?state.watchlist.length:0;
    if(count)a.append(el("small","",num(count)));
    if(route()===id||route()==="project"&&id==="projects")a.setAttribute("aria-current","page");
    nav.append(a);
  }
}
const projectLink = p=>link("#project/"+p.id,p.name,"name");
const title = (name,...rest)=>el("div","row heading",el("h1","",name),...rest);
const panel = (caption,...rest)=>el("section","panel pad",el("h2","",caption),...rest);
const empty = (...items)=>el("div","empty",...items);
function summary() {
  const stat=(symbol,label,value)=>el("div","stat",el("div","meta",icon(symbol),label),el("strong","",value));

  return el("section","stats",
    stat("projects",t("Total projects","Всего проектов"),num(state.total)),
    stat("clock",t("New today","Новые сегодня"),num(state.today)),
    stat("watch",t("Watching","Под наблюдением"),num(state.watchlist.length)),
    stat("source",t("Healthy sources","Источники без ошибок"),num(state.status.filter(s=>s.status==="ok"&&state.sources.includes(s.source)).length)+" / "+num(state.sources.length))
  );
}
function projectRow(p) {
  const d=p.data,growth=p.score.metrics.growth_7d;
  const check=checkbox(selected.has(p.id),t("Compare ","Сравнить ")+p.name,(on,x)=>{
    if(on&&selected.size>=4){x.checked=false;show(t("You can compare up to four projects","Можно сравнить до четырёх проектов"));return}
    if(on)selected.add(p.id);else selected.delete(p.id);
    updateNav();
    document.querySelector("#comparison").replaceChildren(compareLink());
  });
  const about=el("td","",projectLink(p),el("div","desc",d.description),el("div","meta",el("span","source",srcName(p.source)),d.license?"· "+d.license:null,"· "+date(p.first_seen)));
  const cell=(cls,label,v)=>{const td=el("td",cls,v);td.dataset.label=label;return td};
  return el("tr","",el("td","",check),about,
    cell("",t("Language","Язык"),d.language||"—"),cell("num",t("Stars","Звёзды"),num(d.stars)),
    cell("num "+(growth>0?"pos":growth<0?"bad":""),t("7-day growth","Рост за 7 дней"),delta(growth)),
    el("td","",category(p)),cell("",t("Score","Оценка"),score(p)),el("td","",watch(p)));
}
function table(heads,rows,cls="") {
  return el("div","scroll",el("table",cls,el("thead","",el("tr","",heads.map(h=>el("th","",h)))),el("tbody","",rows)));
}
function compareLink() {
  return selected.size?link("#compare",t("Compare (","Сравнить (")+selected.size+")","btn active"):el("span","hint",t("Select projects to compare","Выберите проекты для сравнения"));
}
function list(watched) {
  const run=state.runs[0];
  main.append(title(watched?tabs.watch:t("Project overview","Обзор проектов"),run?el("div","meta",icon("clock"),t("Scan · ","Сканирование · ")+date(run.finished_at||run.started_at),status(run.status)):null));
  if(!watched)main.append(summary());
  const base=state.projects.filter(p=>!watched||p.watched);
  if(!watched&&!base.length&&(!run||run.status==="running")){
    const current=revision;
    main.append(empty(
      el("h2","",run?t("Scanning sources","Идёт проверка источников"):t("Waiting for the first scan","Ожидаем первое сканирование")),
      el("p","hint",t("Results will appear here automatically. The first scan may take several minutes.","Результаты появятся автоматически. Первая проверка может занять несколько минут.")),
      link("#settings",t("Check sources","Проверить источники"))));
    firstScanTimer=setTimeout(()=>{if(!refreshButton.disabled)reload(current)},10000);
    return;
  }
  if(watched){
    const known=new Set(base.map(p=>p.url.toLowerCase().replace(/\/$/,"")));
    const pending=state.watchlist.filter(url=>!known.has(url.toLowerCase().replace(/\/$/,"")));
    if(pending.length)main.append(panel(t("Watching · waiting for first scan","В списке без снимка"),pending.map(url=>el("p","",link(url,url)))));
  }
  const k=watched?"watch":"projects";
  const f=filters[k]??={sort:state.preferences.mode==="business"?"commercial":"score"};
  const controls=el("div","filters"),bar=el("div","row bar"),results=el("div");
  const reset=()=>{filters[k]=null;page=0;render()};
  const search=input("search",f.q);search.placeholder=t("Name or description","Название или описание");
  search.oninput=()=>{f.q=search.value;page=0;refresh()};
  controls.append(el("label","searchbox",t("Search","Поиск"),el("span","search",icon("search"),search)));
  function choose(key,label,options,all) {
    const s=select(all?[["",all],...options]:options,f[key]??"");f[key]=s.value;
    s.onchange=()=>{f[key]=s.value;page=0;refresh()};
    return el("label","",label,s);
  }
  const choices=values=>unique(values).map(x=>[x,x]);
  const threshold=input("number",f.min);threshold.min=0;threshold.max=100;threshold.placeholder="0";
  threshold.oninput=()=>{f.min=threshold.value;page=0;refresh()};
  controls.append(
    choose("source",t("Source","Источник"),unique(base.flatMap(p=>[p.source,...p.data.sources||[]])).map(s=>[s,srcName(s)]),t("All sources","Все источники")),
    choose("language",t("Language","Язык"),choices(base.map(p=>p.data.language)),t("All languages","Все языки")),
    choose("profile",t("Profile","Профиль"),state.profiles.map(p=>[p.id,p.title]),t("All profiles","Все профили")),
    choose("category",t("Category","Категория"),unique(base.map(p=>p.score.category)).map(c=>[c,categoryName(c)]),t("All categories","Все категории")),
    el("label","threshold",t("Min score","Оценка от"),threshold),button(t("Reset","Сбросить"),reset,"flat")
  );
  const comparison=el("div","",compareLink());comparison.id="comparison";
  const count=el("strong");
  bar.append(el("div","flex",count,comparison),choose("sort",t("Sort by","Сортировка"),[
    ["new",t("Newest first","Сначала новые")],["score",t("Score","По оценке")],["growth",t("7-day growth","По росту за 7 дней")],["novelty",t("Novelty","По новизне")],["commercial",t("Commercial potential","По потенциалу")],["stars",t("Stars","По звёздам")]
  ]));
  function refresh(){
    const q=f.q?.trim().toLowerCase();
    const filtered=base.filter(p=>
      (!q||[p.name,p.data.description,...p.data.topics||[]].join(" ").toLowerCase().includes(q))&&
      (!f.source||p.source===f.source||p.data.sources?.includes(f.source))&&
      (!f.language||p.data.language===f.language)&&(!f.profile||p.matches.includes(f.profile))&&
      (!f.category||p.score.category===f.category)&&p.score.total>=Number(f.min||0)
    );
    function value(p){
      const s=p.score;
      const values={new:Date.parse(p.first_seen),score:s.total,growth:s.metrics.growth_7d,novelty:s.points.novelty,commercial:s.points.commercial,stars:p.data.stars};
      return values[f.sort]??-Infinity;
    }
    filtered.sort((a,b)=>value(b)-value(a)||b.score.total-a.score.total||b.id-a.id);
    count.textContent=t("Results · ","Найдено ")+num(filtered.length)+(state.total>state.projects.length&&!watched?t(" among "," среди ")+num(state.projects.length)+t(" recent and watched projects"," последних и отслеживаемых"):"");
    const pages=Math.ceil(filtered.length/pageSize);
    page=Math.max(0,Math.min(page,pages-1));
    if(!filtered.length){
      results.replaceChildren(empty(base.length?t("No matches","Нет совпадений"):watched?t("Use the bookmark icon to watch a project.","Добавьте проект в наблюдение с помощью значка закладки."):t("No results yet. Check your sources in Settings.","Результатов ещё нет. Проверьте состояние источников в настройках."),base.length?el("div","",button(t("Clear filters","Сбросить фильтры"),reset)):null));return;
    }
    results.replaceChildren(table(["",t("Project","Проект"),t("Language","Язык"),t("Stars","Звёзды"),t("7-day growth","Рост за 7 дней"),t("Category","Категория"),t("Score","Оценка"),""],filtered.slice(page*pageSize,(page+1)*pageSize).map(projectRow),"list"));
    if(pages>1){
      const move=n=>{page+=n;refresh();controls.scrollIntoView()};
      const prev=button(t("Back","Назад"),()=>move(-1)),next=button(t("Next","Далее"),()=>move(1));
      prev.disabled=page===0;next.disabled=page===pages-1;
      results.append(el("div","row bar",el("span","hint",t("Page ","Страница ")+(page+1)+t(" of "," из ")+pages),el("div","flex",prev,next)));
    }
  }
  refresh();main.append(el("section","panel",controls,bar,results));
}

function compare(){
  const items=[...selected].map(id=>byId.get(id)).filter(Boolean);
  main.append(title(tabs.compare,link("#projects",t("Select projects","Выбрать проекты"),"btn")));
  if(!items.length){main.append(empty(t("Select up to four projects using the checkboxes in the list.","Отметьте до четырёх проектов флажками в списке.")));return}
  const rows=[];
  if(language==="en")main.append(reportNote());
  const add=(label,get)=>rows.push(el("tr","",el("th","",label),items.map(p=>el("td","",get(p)??"—"))));
  add(t("Total","Итог"),score);add(t("Category","Категория"),category);add(t("Profiles","Профили"),profileList);
  add(t("Language","Язык"),p=>p.data.language);add(t("License","Лицензия"),p=>p.data.license);add(t("Stars","Звёзды"),p=>num(p.data.stars));add(t("Last 7 days","За 7 дней"),p=>delta(p.score.metrics.growth_7d));
  for(const [key,[label,max]] of Object.entries(metrics))add(label,p=>num(p.score.points[key])+" / "+max);
  add(t("Risks","Риски"),p=>bullets(p.score.risks));add(t("Novelty assessment","Вывод о новизне"),p=>p.score.novelty);
  add(t("Utility","Польза"),p=>p.score.utility);add(t("Commercial assessment","Коммерция"),p=>p.score.commercial);
  main.append(el("section","panel",table([t("Metric","Показатель"),...items.map(p=>el("div","",projectLink(p),button(t("Remove","Убрать"),()=>{selected.delete(p.id);render()})))],rows,"compare")));
}
function clusters(){
  main.append(title(tabs.clusters,el("span","hint",t("Projects grouped by shared topics","Группы проектов с общей темой"))));
  const cards=[...state.clusters].sort((a,b)=>Date.parse(b.first_seen)-Date.parse(a.first_seen)||b.projects.length-a.projects.length).map(c=>{
    const items=c.projects.map(id=>byId.get(id)).filter(Boolean).sort((a,b)=>b.score.total-a.score.total);
    const links=items.map(p=>projectLink(p));
    return el("section","cluster panel pad",el("div","row",el("h2","",c.topic),badge(num(c.projects.length),"good")),
      el("div","hint",t("First seen ","Впервые ")+date(c.first_seen)+" · "+(c.previous_count?t("Change ","Изменение ")+delta(c.projects.length-c.previous_count):t("First observation","Первая выборка"))),
      links.slice(0,4),links.length>4?el("details","",el("summary","",t("More · ","Ещё ")+(links.length-4)),links.slice(4)):null);
  });
  main.append(cards.length?el("div","grid clusters",cards):empty(t("No shared topics yet.","Пока не найдено общих тем для нескольких проектов.")));
}
function bullets(items){
  return items?.length?el("ul","",items.map(x=>el("li","",x))):el("span","muted",t("No data","Нет данных"));
}
function facts(obj){return el("dl","",Object.entries(obj).map(([label,v])=>el("div","",el("dt","",label),el("dd","",v??"—"))))}
function chart(history,label,get){
  const rows=history.map(x=>[Date.parse(x.fetched_at),get(x)]).filter(([t])=>Number.isFinite(t));
  const vals=rows.map(x=>x[1]).filter(Number.isFinite);
  const box=el("section","",el("h3","",label));
  if(vals.length<2){
    box.append(el("p","muted",vals.length?t("First value ","Первое значение ")+num(vals[0])+t(". The chart will appear after the second observation.",". График появится после второго измерения."):t("No observations.","Нет измерений.")));
    return box;
  }
  const lo=Math.min(...vals),hi=Math.max(...vals),span=rows.at(-1)[0]-rows[0][0];
  const plot=svg("svg",{class:"chart",viewBox:"0 0 490 142",role:"img","aria-label":label+t(" from "," от ")+num(lo)+t(" to "," до ")+num(hi)});
  for(const [v,y] of (hi===lo?[[lo,70]]:[[hi,12],[lo,130]])){
    const text=svg("text",{x:76,y:y+4,"text-anchor":"end"});text.textContent=num(v);
    plot.append(text,svg("line",{x1:82,x2:480,y1:y,y2:y}));
  }
  let path="",move=true;
  for(const [time,value] of rows){
    if(!Number.isFinite(value)){move=true;continue}
    const x=82+398*(time-rows[0][0])/(span||1),y=hi===lo?70:12+118*(hi-value)/(hi-lo);
    path+=(move?"M":"L")+x+" "+y;
    const dot=svg("circle",{cx:x,cy:y,r:3}),tooltip=svg("title",{});
    tooltip.textContent=date(new Date(time).toISOString())+" · "+num(value);
    dot.append(tooltip);plot.append(dot);move=false;
  }
  plot.append(svg("path",{d:path}));
  box.append(plot,el("div","row hint",date(history[0].fetched_at),date(history.at(-1).fetched_at)));
  return box;
}
async function detail(id,rev){
  main.append(empty(t("Loading project…","Загрузка проекта…")));
  const response=await api("project/"+id);
  if(rev!==revision)return;
  const {project:p,history,analyses,sources:links}=response;
  const d=p.data,s=p.score,m=s.metrics;
  document.title=p.name+" · ForgeGlimpse";
  const back=routeFromDetail();
  main.replaceChildren(el("div","gap",link(back,"← "+tabs[back.slice(1)])),title(p.name,el("div","flex",watch(p,true),link(p.url,[t("Open project","Открыть проект"),icon("arrow")],"btn primary"))));
  if(language==="en")main.append(reportNote());
  const overview=el("section","panel pad detail",
    el("div","row gap",el("div","flex",score(p),category(p),badge(srcName(p.source))),el("div","hint",t("Snapshot · ","Снимок · ")+date(p.last_seen))),
    el("h2","",t("Overview","Что делает")),el("p","",d.description||t("No description provided.","Описание не найдено.")),
    el("div","box",facts({[t("Age in days","Возраст, дней")]:num(m.age_days),[t("Language","Язык")]:d.language,[t("License","Лицензия")]:d.license,[t("Stars","Звёзды")]:num(d.stars),[t("Last 24 hours","За 24 часа")]:delta(m.growth_1d),[t("Last 7 days","За 7 дней")]:delta(m.growth_7d),[t("Last 30 days","За 30 дней")]:delta(m.growth_30d),[t("Last commit","Последний коммит")]:date(d.last_commit_at),[t("Active contributors","Активные авторы")]:num(d.active_contributors),[t("Release","Релиз")]:d.release,[t("Release date","Дата релиза")]:date(d.last_release_at),[t("Forks","Форки")]:num(d.forks),[t("Package downloads","Загрузки пакета")]:num(d.downloads),[t("Docker pulls","Скачивания образа")]:num(d.pulls),[t("Open issues","Открытые задачи")]:num(d.issues),[t("Open PRs","Открытые PR")]:num(d.prs)})),
    el("p","box",el("strong","",t("Profiles · ","Профили · ")),profileList(p))
  );
  if(d.partial_errors?.length)overview.append(el("p","hint",t("Missing data · ","Неполные данные · ")+d.partial_errors.join(", ")));
  if(d.detail_as_of)overview.append(el("p","hint",t("Last detailed check · ","Последняя подробная проверка · ")+date(d.detail_as_of)));
  const rationale=panel(t("Score breakdown","Почему такая оценка"),bullets(s.reasons),el("p","hint",s.unknowns));
  const usefulness=panel(t("Novelty assessment","Что нового"),el("p","",s.novelty),s.nearest?el("p","",t("Similar project · ","Похожий проект · "),link(s.nearest.url,s.nearest.name)):null,
    el("h3","",t("Practical use","Практическая польза")),el("p","",s.utility),el("h3","",t("Commercial potential","Коммерческий потенциал")),el("p","",s.commercial),
    el("h3","",t("Risks","Риски")),bullets(s.risks),el("h3","",t("Next checks","Что проверить")),bullets(s.checks));
  if(d.findings?.length)usefulness.append(el("details","box",el("summary","",t("Security findings · ","Замечания безопасности · ")+d.findings.length),bullets(d.findings.map(x=>[x.severity,x.kind,x.detail].filter(Boolean).join(" · ")))));
  const total=x=>x.score?.total??x.score;
  const historyTable=table([t("Date","Дата"),t("Stars","Звёзды"),t("Score","Оценка"),t("Category","Категория"),t("Rationale","Обоснование")],[...history].reverse().map(x=>el("tr","",
    el("td","",date(x.fetched_at)),el("td","",num(x.stars)),el("td","",num(total(x))),
    el("td","",categoryName(x.score?.category)||"—"),el("td","",x.score?.reasons?el("details","",el("summary","",t("Reasons","Причины")),bullets(x.score.reasons)):"—")
  )));
  main.append(overview,el("div","grid detail",rationale,usefulness),
    panel(t("History","История наблюдений"),el("div","grid box",chart(history,t("Stars","Звёзды"),x=>x.stars),chart(history,t("Score","Оценка"),total)),el("div","history",historyTable)));
  if(analyses.length)main.append(panel(t("Analysis","Анализ модели"),analyses.map(a=>el("details","box",
    el("summary","",[a.task,a.model,date(a.created_at)].join(" · ")),
    Object.entries(a.result).map(([k,v])=>el("p","",el("strong","",({inference:t("Inference","Вывод"),hypothesis:t("Hypothesis","Гипотеза"),unknown:t("Unknown","Неизвестно"),checks:t("Checks","Проверить")})[k]||k," · "),typeof v==="string"?v:JSON.stringify(v)))
  ))));
  main.append(panel(t("Sources","Источники"),links.length?links.map(x=>el("p","",link(x.evidence,[srcName(x.source)," · ",date(x.fetched_at)," ↗"]))):link(response.evidence||p.url,t("View source","Перейти к данным"))));
}
let previousTab="projects";
function routeFromDetail(){return "#"+previousTab}


function toggle(set,key,on){if(on)set.add(key);else set.delete(key)}

function sourceOptions(enabled,showStatus=false){
  const choices=el("div","choices box");
  const statusBySource=new Map(state.status.map(s=>[s.source,s]));
  for(const id of state.available){
    const stat=showStatus&&statusBySource.get(id);
    const check=checkbox(enabled.has(id),srcName(id),on=>toggle(enabled,id,on));
    choices.append(el("div","",el("label","switch",check,srcName(id),stat?status(stat.status):null),
      showStatus?el("div","hint",stat?date(stat.checked_at)+" · "+num(stat.count):t("Not checked yet","Без проверок")):null));
  }
  return choices;
}

// Fetch only after a user opts in or requests a draft. Keep saved choices on a failed refresh.
function modelPicker(preferred,onChange,retain=false){
  const list=el("select"),note=el("p","hint");
  note.setAttribute("role","status");
  const refresh=button(t("Check models","Проверить модели"),load);
  const view=el("div","model box",el("div","flex",el("label","",t("Local Ollama model","Локальная модель Ollama"),list),refresh),note);
  list.onchange=()=>{preferred=list.value;onChange(preferred)};
  function populate(names){
    list.replaceChildren(new Option(t("Choose a model","Выберите модель"),""));
    for(const name of new Set(names))list.add(new Option(name,name));
    list.value=names.includes(preferred)?preferred:"";
    onChange(list.value);
  }
  if(retain&&preferred)list.add(new Option(preferred,preferred,true,true));
  async function load(){
    if(refresh.disabled)return;
    refresh.disabled=list.disabled=true;
    if(!retain)onChange("");
    note.textContent=t("Looking for installed models…","Ищем установленные модели…");
    try{
      const models=(await api("models")).models.filter(name=>!name.toLowerCase().includes("cloud"));
      populate(models);
      note.textContent=!models.length?t("No models found. Start Ollama and install a model.","Модели не найдены. Запустите Ollama и установите модель."):
        preferred&&!models.includes(preferred)?t("Configured model unavailable. Choose another model or check Ollama.","Указанная модель недоступна. Выберите другую или проверьте Ollama."):"";
    }catch(e){
      if(!retain)populate([]);
      note.textContent=t("Cannot reach Ollama. ","Ollama недоступна. ")+e.message;
    }finally{refresh.disabled=list.disabled=false}
  }
  return {view,load};
}

function scanControls(prefs){
  const modes=[
    ["standard",t("Standard","Стандартный"),t("Uses the TOML schedule, every 6 hours by default.","Расписание из TOML, по умолчанию каждые 6 часов.")],
    ["eco",t("Economy","Экономный"),t("Every 12 hours, up to 20 projects per source.","Каждые 12 часов, до 20 проектов из каждого источника.")],
    ["research",t("Research","Исследовательский"),t("Every 6 hours, up to 4 detailed analyses.","Каждые 6 часов, до 4 подробных анализов.")],
    ["business",t("Business","Бизнес"),t("Sort projects by commercial potential first.","Сначала показывать проекты с высоким коммерческим потенциалом.")],
    ["local",t("Local AI","Локальный ИИ"),t("Enable analysis with a local Ollama model.","Включить анализ локальной моделью Ollama.")],
  ];
  const mode=select(modes,prefs.mode);
  const hint=el("p","hint");
  const model=modelPicker(prefs.model,name=>prefs.model=name,prefs.llm_enabled);
  const ollama=t("Analyze projects with Ollama","Анализировать проекты через Ollama");
  const llm=checkbox(prefs.llm_enabled,ollama,on=>{prefs.llm_enabled=on;sync()});
  const alerts=t("Send notifications to Telegram","Отправлять уведомления в Telegram");
  const tg=checkbox(state.telegram_ready&&prefs.telegram_enabled,alerts,on=>prefs.telegram_enabled=on);
  tg.disabled=!state.telegram_ready;
  if(!state.telegram_ready)prefs.telegram_enabled=false;

  function sync(){
    hint.textContent=modes.find(x=>x[0]===mode.value)[2];
    llm.disabled=mode.value==="local";
    if(llm.disabled)prefs.llm_enabled=true;
    llm.checked=prefs.llm_enabled;
    model.view.hidden=!llm.checked;
    if(llm.checked)model.load();
  }
  mode.onchange=()=>{
    if(prefs.mode==="local")prefs.llm_enabled=false;
    prefs.mode=mode.value;sync();
  };
  sync();
  return {
    mode:el("div","mode",el("label","",t("Scan mode","Режим сканирования"),mode),hint),
    integrations:el("div","integrations",
      el("label","switch",llm,ollama),
      el("p","hint",t("Optional. Project data goes to your local Ollama server.","Необязательно. Данные проектов передаются на ваш локальный сервер Ollama.")),
      model.view,
      el("div","box",el("label","switch",tg,alerts),
        el("p","hint",state.telegram_ready?t("Uses the server’s configured chat.","Используется чат из настроек сервера."):
          t("Set the bot token and chat ID in .env and restart ForgeGlimpse to enable notifications.","Укажите токен бота и ID чата в .env и перезапустите ForgeGlimpse, чтобы включить уведомления."))))
  };
}
function canSave(enabled,prefs){
  if(!enabled.size){
    show(t("Select at least one source.","Выберите хотя бы один источник."),true);return false;
  }
  if(prefs.llm_enabled&&!prefs.model){
    show(t("Choose an Ollama model or disable AI analysis.","Выберите модель Ollama или отключите ИИ-анализ."),true);return false;
  }
  return true;
}

function wizard(){
  const heading=t("Set up ForgeGlimpse","Настройка ForgeGlimpse");
  document.title=heading;
  const languageSelect=select([["en","English"],["ru","Русский"]],language);
  languageSelect.onchange=switchLanguage;
  const enabled=new Set(state.sources);
  const selectedIds=new Set(state.profiles.map(p=>p.id));
  const prefs={...state.preferences};
  const controls=scanControls(prefs);
  const interests=el("div","interests");
  const custom=[];
  const form=profileEditor(custom,prefs,state.profiles);
  const defaults=new Map([["Local AI","Локальный ИИ"],["Music technology","Музыкальные технологии"],["Self-hosting","Сервисы на своём сервере"]]);
  for(const p of state.profiles){
    const name=t(p.title,defaults.get(p.title)||p.title);
    interests.append(el("label","switch interest",checkbox(true,name,on=>toggle(selectedIds,p.id,on)),
      el("span","",el("strong","",name),el("span","hint",p.keywords.slice(0,3).join(", ")))));
  }
  const steps=[
    panel(t("What interests you?","Что вам интересно?"),
      el("p","hint gap",t("Start with ready-made search profiles or clear all topics for global discovery only. Or add a new profile below.","Выберите готовые профили поиска или снимите все флажки для общего поиска. Свой профиль можно добавить ниже.")),
      el("label","lang-field",t("Interface language","Язык интерфейса"),languageSelect),interests,form.view),
    panel(t("How should we search?","Как искать проекты?"),controls.mode,
      el("h3","box",t("Sources","Источники")),
      el("p","hint",t("Choose at least one. These sources apply to all profiles.","Выберите хотя бы один источник. Этот список общий для всех профилей.")),sourceOptions(enabled)),
    panel(t("Optional integrations","Дополнительные возможности"),controls.integrations)
  ];
  let step=0;
  const count=badge("","info");
  const back=button(t("Back","Назад"),()=>{step--;draw()});
  const next=button("",()=>{
    if(step===0&&!form.validate())return;
    if(step===0)form.disconnect();
    if(step===1&&!enabled.size){canSave(enabled,prefs);return}
    if(step<steps.length-1){step++;draw();return}
    if(!canSave(enabled,prefs))return;
    const profiles=state.profiles.filter(p=>selectedIds.has(p.id)).concat(custom);
    change("settings",{profiles,sources:[...enabled],preferences:prefs},t("Setup complete","Настройки сохранены"),next);
  },"primary");
  function draw(){
    count.textContent=t("Step ","Шаг ")+(step+1)+t(" of "," из ")+steps.length;
    back.disabled=step===0;
    next.textContent=step===steps.length-1?t("Finish setup","Завершить настройку"):t("Next","Далее");
    main.replaceChildren(el("div","wizard",title(heading,count),steps[step],el("div","row",back,next)));
    window.scrollTo(0,0);
    main.focus({preventScroll:true});
  }
  draw();
}

const ranges={priority:[1,10],min_age:[0,36500],max_age:[0,36500],interval_minutes:[1,525600]};
const termKeys=["keywords","synonyms","topics","languages","exclude"];
const profileKeys=["id","title",...termKeys,...Object.keys(ranges),"sources"];
const byteLength=value=>new TextEncoder().encode(value).length;
const invalidProfile=t("Check the name, unique ID (A–Z, a–z, digits, - or _), keywords, sources and ranges.","Проверьте название, уникальный код из латинских букв, цифр, дефиса или подчёркивания, ключевые слова, источники и диапазоны.");
const profileLimit=t("You can have up to 100 profiles.","Можно добавить до 100 профилей.");

function validProfile(p){
  return p&&typeof p.id==="string"&&/^[A-Za-z0-9_-]{1,50}$/.test(p.id)&&
    typeof p.title==="string"&&p.title.trim()&&byteLength(p.title)<=256&&
    termKeys.every(k=>Array.isArray(p[k])&&p[k].every(s=>typeof s==="string"&&s.trim()&&byteLength(s)<=128&&!/["\n\r]/.test(s)))&&
    p.keywords.length&&Array.isArray(p.sources)&&p.sources.length&&
    p.sources.every(s=>s==="*"||state.available.includes(s))&&
    Object.entries(ranges).every(([k,[min,max]])=>Number.isInteger(p[k])&&p[k]>=min&&p[k]<=max)&&p.max_age>=p.min_age;
}
// Deliberately copy only profile fields. Server settings, tokens and draft prompts stay out of JSON.
function profileData(p){return Object.fromEntries(profileKeys.map(k=>[k,p[k]]))}
function uniqueId(profiles,base){
  let id=base;
  for(let n=2;profiles.some(p=>p.id===id);n++)id=base.slice(0,49-String(n).length)+"-"+n;
  return id;
}

function profileTransfer(profiles,edit,validate){
  const picker=input("file","");
  picker.accept=".json,application/json";
  picker.hidden=true;
  picker.onchange=async()=>{
    const file=picker.files[0];
    if(!file)return;
    picker.value="";
    try{
      if(file.size>1024*1024)throw Error(t("Choose a file up to 1 MiB.","Выберите файл до 1 МиБ."));
      const data=JSON.parse(await file.text());
      const incoming=Array.isArray(data)?data:Array.isArray(data?.profiles)?data.profiles:[data];
      if(!incoming.length||incoming.length>100||new Set(incoming.map(p=>p?.id)).size!==incoming.length)throw Error(t("Expected 1–100 profiles with distinct IDs.","Нужно от 1 до 100 профилей с уникальными кодами."));
      const additions=[],updates=[],seen=new Set(profiles.map(p=>p.id));
      for(const [i,p] of incoming.entries()){
        if(!validProfile(p))throw Error(t("Profile ","Профиль ")+(i+1)+". "+invalidProfile);
        if(seen.has(p.id))updates.push(p.id);
        else additions.push(p.id);
      }
      if(profiles.length+additions.length>100)throw Error(profileLimit);
      if(updates.length&&!confirm(t("Replace existing profiles with these IDs? ","Заменить профили с этими кодами? ")+updates.join(", ")))return;
      for(const profile of incoming){
        const i=profiles.findIndex(p=>p.id===profile.id);
        profiles[i<0?profiles.length:i]=profileData(profile);
      }
      dirty=true;
      edit(profiles.findIndex(p=>p.id===incoming[0].id));
      show(t("Imported. Review profiles and save settings.","Импортировано. Проверьте профили и сохраните настройки."));
    }catch(e){
      show(t("Import failed. ","Ошибка импорта. ")+(e instanceof SyntaxError?t("Invalid JSON.","Некорректный JSON."):e.message),true);
    }
  };
  const download=button(t("Export JSON","Экспорт JSON"),()=>{
    if(!profiles.length){show(t("Add a profile first.","Сначала добавьте профиль."),true);return}
    if(!validate())return;
    const blob=new Blob([JSON.stringify(profiles.map(profileData),null,2)+"\n"],{type:"application/json"});
    const a=el("a");
    a.href=URL.createObjectURL(blob);
    a.download="forgeglimpse-profiles.json";
    a.click();
    setTimeout(()=>URL.revokeObjectURL(a.href),1000);
  });
  return el("div","flex",picker,button(t("Import JSON","Импорт JSON"),()=>picker.click()),download);
}

function draftProfile(prefs,append){
  const description=el("textarea");
  description.rows=3;
  description.maxLength=4096;
  description.placeholder=t("Find tools for recording music and editing MIDI files.","Ищу инструменты для записи музыки и редактирования MIDI.");
  const provider=select([["",t("Choose a provider","Выберите сервис")],["ollama",t("Ollama · local","Ollama · локально")],["openai","OpenAI"],["openrouter","OpenRouter"]],"");
  const connection=el("div","box"),status=el("p","hint");
  status.setAttribute("role","status");
  const key=input("password","");
  key.autocomplete="off";key.maxLength=1024;key.spellcheck=false;
  const list=select([],"");
  let sessionKey="",model="";
  function reset(){
    sessionKey=key.value=model=status.textContent="";
    list.replaceChildren();
    connection.replaceChildren();
    generate.disabled=true;
  }
  function lock(yes){
    provider.disabled=connect.disabled=description.disabled=list.disabled=key.disabled=disconnect.disabled=yes;
    for(const control of connection.querySelectorAll(".model select,.model button"))control.disabled=yes;
    generate.disabled=yes||!model;
  }
  const connect=button(t("Connect","Подключить"),async()=>{
    const token=key.value.trim();
    if(!token||!/^[!-~]+$/.test(token)){key.focus();return}
    lock(true);
    status.textContent=t("Checking the key and loading models…","Проверяем ключ и загружаем модели…");
    try{
      const {models}=await api("draft-models",{provider:provider.value},token);
      if(!connect.isConnected)return;
      if(!models.length){status.textContent=t("No compatible models found. Try another provider.","Совместимых моделей нет. Выберите другой сервис.");return}
      sessionKey=token;key.value="";
      list.replaceChildren(new Option(t("Choose a model","Выберите модель"),""));
      for(const name of models)list.add(new Option(name,name));
      connection.replaceChildren(el("div","flex",el("label","",t("Cloud model","Облачная модель"),list),disconnect));
      status.textContent=t("Connected. Only the description below will be sent for drafting. Charges may apply.","Подключено. Для черновика отправится только описание ниже. Запрос может быть платным.");
    }catch{
      status.textContent=t("Connection failed. Check the key, model access and network, then retry.","Не удалось подключиться. Проверьте ключ, доступ к моделям и сеть. Повторите попытку.");
    }finally{lock(false)}
  });
  const disconnect=button(t("Disconnect","Отключить"),()=>{provider.value="";reset()});
  list.onchange=()=>{model=list.value;generate.disabled=!model};
  provider.onchange=()=>{
    reset();
    if(!provider.value)return;
    if(provider.value==="ollama"){
      const picker=modelPicker(prefs.model,value=>{if(connection.contains(picker.view)){model=value;generate.disabled=!value}});
      connection.append(picker.view);
      picker.load();
    }else{
      connection.append(el("p","hint",t("Use your own API key. It stays in memory while this editor is open. Connecting checks access without sending your description.","Введите свой API-ключ. Он остаётся в памяти на время работы с редактором. При подключении проверяется доступ, описание не отправляется.")),
        el("div","flex box",el("label","",t("API key","API-ключ"),key),connect));
    }
  };
  const generate=button(t("Generate draft","Создать черновик"),async()=>{
    const text=description.value.trim();
    if(!text||byteLength(text)>4096){show(t("Describe your interests in up to 4096 bytes.","Введите описание до 4096 байт."),true);description.focus();return}
    if(!model)return;
    const payload={description:text,model};
    const cloud=provider.value!=="ollama";
    if(cloud){
      if(!sessionKey)return;
      const name=provider.selectedOptions[0].textContent;
      if(!confirm(t("Send this description to ","Отправить описание в ")+name+" · "+model+t("? This request may cost money.","? Запрос может быть платным.")+"\n\n"+text))return;
      Object.assign(payload,{provider:provider.value,confirm_cloud:true});
    }
    lock(true);
    status.textContent=cloud?t("Creating draft…","Создаём черновик…"):t("Waiting for Ollama. This may take several minutes.","Ожидаем ответ Ollama. Это может занять несколько минут.");
    try{
      const draft=await api("profile-draft",payload,sessionKey);
      if(!generate.isConnected)return;
      if(!validProfile(draft))throw Error(invalidProfile);
      status.textContent="";
      if(append(profileData(draft))){
        show(t("Review the draft before saving.","Проверьте черновик перед сохранением."));
        description.value="";
        provider.value="";reset();view.open=false;
      }
    }catch{
      status.textContent=t("Draft failed. Check the model, quota and connection. Retry or create the profile manually.","Черновик не получен. Проверьте модель, лимиты и подключение. Повторите попытку или заполните профиль вручную.");
    }finally{lock(false)}
  },"primary");
  generate.disabled=true;
  const view=el("details","box draft",
    el("summary","",t("Create from a description · AI optional","Создать по описанию с помощью ИИ")),
    el("label","",t("Provider","Сервис"),provider),connection,
    el("label","",t("What should ForgeGlimpse look for?","Что должен искать ForgeGlimpse?"),description),
    el("p","hint",t("Leave out passwords and private data. This does not turn on automatic AI analysis.","Не вводите пароли и личные данные. Автоматический ИИ-анализ проектов останется без изменений.")),
    status,el("div","flex",generate));
  view.oninput=e=>e.stopPropagation();
  return view;
}

function profileEditor(profiles,prefs,reserved=[]){
  const menu=el("div","profiles"),editor=el("div");
  const fields={id:t("Profile ID","Код профиля"),title:t("Name","Название"),keywords:t("Keywords","Ключевые слова"),synonyms:t("Synonyms","Синонимы"),topics:t("GitHub topics","Темы GitHub"),languages:t("Programming languages","Языки программирования"),exclude:t("Exclude","Исключения"),priority:t("Priority · 1–10","Приоритет · 1–10"),min_age:t("Min age in days","Возраст от, дней"),max_age:t("Max age in days","Возраст до, дней"),interval_minutes:t("Interval in minutes","Интервал, мин")};
  const hints={
    title:t("Give this search a short name, e.g. Sheet music.","Назовите тему, например «Нотные редакторы»."),
    keywords:t("Enter phrases separated by commas. One match is enough. English often finds more projects.","Введите фразы через запятую. Достаточно одного совпадения. Английские слова часто дают больше результатов."),
    id:t("Assigned automatically. Keep it unique. Letters A–Z, numbers, - and _ are allowed.","Заполняется автоматически. Допустимы латинские буквы, цифры, дефис и подчёркивание."),
    synonyms:t("Alternative terms, e.g. score editor, notation software.","Другие названия темы, например score editor, notation software."),
    topics:t("Repository tags, e.g. music-notation.","Метки репозиториев, например music-notation."),
    languages:t("A language match is sufficient on its own, e.g. Rust.","Совпадение языка, например Rust, само по себе добавит проект в профиль."),
    exclude:t("Skip results with these phrases even when they match. Example: homework.","Пропускать проекты с этими словами даже при совпадении. Например, homework."),
    priority:t("Higher values add more weight to matching projects.","Чем выше значение, тем больше вклад профиля в рейтинг."),
    min_age:t("Use 0 to include new projects and those of unknown age.","0 включает новые проекты и проекты с неизвестным возрастом."),
    max_age:t("730 days covers the last two years.","730 дней — примерно два года с момента создания."),
    interval_minutes:t("360 minutes is 6 hours. The scan schedule and API limits also apply.","360 минут — 6 часов. Частота зависит и от расписания сбора и лимитов API.")
  };
  function edit(i){
    menu.replaceChildren(...profiles.map((p,index)=>button(p.title||p.id||t("New profile","Новый профиль"),()=>edit(index),i===index?"active":"")));
    editor.replaceChildren();
    const p=profiles[i];
    if(!p&&reserved.length)return;
    if(!p){editor.append(el("p","muted",t("Add a profile to search by topic.","Добавьте профиль для тематического поиска.")));return}
    const inputs=el("div","grid fields");
    const more=el("div","grid fields box");
    const advanced=el("details","box",el("summary","",t("Advanced settings","Дополнительные настройки")),more);
    for(const [key,label] of Object.entries(fields)){
      const isList=Array.isArray(p[key]);
      const field=isList?el("textarea"):input(ranges[key]?"number":"text",p[key]);
      if(isList)field.value=p[key].join("\n");
      if(ranges[key])[field.min,field.max]=ranges[key];
      if(key==="id")field.maxLength=50;
      if(key==="title")field.placeholder=t("e.g. Sheet music","Например, нотные редакторы");
      if(key==="keywords")field.placeholder="musicxml, sheet music";
      field.name=key;
      field.oninput=()=>{
        p[key]=isList?field.value.split(/[,\n]/).map(s=>s.trim()).filter(Boolean):ranges[key]?field.valueAsNumber:field.value.trim();
        if(key==="title"||key==="id")menu.children[i].textContent=p.title||p.id||t("New profile","Новый профиль");
      };
      const basic=key==="title"||key==="keywords";
      field.required=basic;
      field.setAttribute("aria-label",label);
      field.setAttribute("aria-describedby","hint-"+key);
      const hint=el("span","hint",hints[key]);hint.id="hint-"+key;
      (basic?inputs:more).append(el("label","",label,field,hint));
    }
    const selectedSources=new Set(p.sources);
    const sourceOptions=el("div","choices");
    function draw(){
      sourceOptions.replaceChildren();
      for(const id of ["*",...state.available]){
        const label=id==="*"?t("All sources","Любой источник"):srcName(id);
        const cb=checkbox(selectedSources.has(id),label,on=>{
          if(id==="*"&&on)selectedSources.clear();
          toggle(selectedSources,id,on);p.sources=[...selectedSources];draw();
        });
        cb.disabled=id!=="*"&&selectedSources.has("*");
        sourceOptions.append(el("label","switch",cb,label));
      }
    }
    draw();
    advanced.append(el("fieldset","",el("legend","",t("Profile sources","Источники профиля")),sourceOptions));
    editor.append(inputs,advanced,button(t("Remove profile","Убрать профиль"),()=>{
      if(!confirm(t("Remove this profile? Changes take effect after saving.","Убрать профиль из списка? Изменения вступят в силу после сохранения.")))return;
      dirty=true;profiles.splice(i,1);edit(Math.max(0,i-1));
    },"danger"));
  }
  function append(profile){
    if(profiles.length+reserved.length>=100){show(profileLimit,true);return false}
    profile.id=uniqueId([...reserved,...profiles],profile.id);
    profiles.push(profile);
    dirty=true;
    edit(profiles.length-1);
    editor.scrollIntoView();
    editor.querySelector('[name="title"]').focus({preventScroll:true});
    return true;
  }
  const add=button(t("Add profile","Добавить профиль"),()=>append({
    id:"profile",title:"",keywords:[],synonyms:[],topics:[],languages:[],exclude:[],
    priority:5,min_age:0,max_age:730,interval_minutes:360,sources:["*"]
  }),"primary");
  function validate(){
    if(drafts.querySelector("select").disabled){show(t("Wait for the request to finish.","Дождитесь завершения запроса."),true);return false}
    const ids=new Set(reserved.map(p=>p.id));
    for(const [i,p] of profiles.entries()){
      if(!validProfile(p)||ids.has(p.id)){
        edit(i);editor.scrollIntoView();
        const missing=!p.title.trim()?"title":!p.keywords.length?"keywords":null;
        if(!missing)editor.querySelector("details").open=true;
        if(missing)editor.querySelector('[name="'+missing+'"]').focus();
        show(missing?t("Enter a name and at least one keyword.","Укажите название и хотя бы одно ключевое слово."):invalidProfile,true);return false;
      }
      ids.add(p.id);
    }
    return true;
  }
  edit(0);
  const drafts=draftProfile(prefs,append);
  const view=el("div","profile-form",
      el("p","hint",t("To create a profile manually, enter a name and keywords. All other settings are optional.","Для ручного создания достаточно названия и ключевых слов. Остальные настройки можно оставить как есть.")),
      el("div","row box",add,reserved.length?null:profileTransfer(profiles,edit,validate)),
      reserved.length?null:el("p","hint share",t("JSON includes profile names and search terms. Review them before sharing.","В JSON попадут названия профилей и поисковые фразы. Проверьте их перед публикацией.")),
      drafts,
      el("div","grid edit box",el("div","",menu),editor));
  return {view,validate,disconnect:()=>{const service=drafts.querySelector("select");service.value="";service.onchange()}};
}

function settings(){
  const profiles=structuredClone(state.profiles);
  const enabled=new Set(state.sources);
  const choices=sourceOptions(enabled,true);
  const prefs={...state.preferences};
  const controls=scanControls(prefs);
  const form=profileEditor(profiles,prefs);
  const validate=form.validate;
  const save=button(t("Save settings","Сохранить настройки"),()=>{
    if(!canSave(enabled,prefs)||!validate())return;
    change("settings",{profiles,sources:[...enabled],preferences:prefs},t("Settings saved","Настройки сохранены"),save);
  },"primary");
  const reset=button(t("Restore TOML defaults","Вернуть настройки из TOML"),()=>{
    if(confirm(t("Replace these settings with TOML defaults?","Заменить текущие настройки значениями из файлов TOML?")))change("settings",{reset:true},t("Restored TOML defaults","Восстановлены настройки TOML"),reset);
  });
  main.append(title(tabs.settings,badge(state.overridden?t("Saved settings","Настройки из базы"):t("TOML defaults","Настройки из TOML"),"info")),
    panel(t("Scanning and integrations","Сканирование и интеграции"),el("div","grid box",controls.mode,controls.integrations)),
    panel(t("Sources","Источники"),el("p","hint",t("Select sources to scan. Each source shows the status, time and result count of its latest scan.","Отмеченные источники участвуют в сканировании. Указаны статус, время и число результатов последней проверки.")),choices),
    panel(t("Profiles","Профили"),form.view),
    el("div","row panel actions",reset,save));
  main.oninput=()=>{dirty=true};
  if(state.runs.length)main.append(panel(t("Recent scans","Последние сканирования"),el("div","history",table([t("Started","Начало"),t("Finished","Завершение"),t("Status","Статус"),t("Projects","Проектов")],state.runs.map(run=>el("tr","",el("td","",date(run.started_at)),el("td","",date(run.finished_at)),el("td","",status(run.status)),el("td","",num(run.processed))))))));
}
async function render(){
  if(!state)return;
  clearTimeout(firstScanTimer);
  const rev=++revision;
  main.replaceChildren();
  main.oninput=null;
  const tab=route();
  document.title=(Object.hasOwn(tabs,tab)?tabs[tab]:t("Project","Проект"))+" · ForgeGlimpse";
  nav.hidden=refreshButton.hidden=!state.setup_complete;
  if(!state.setup_complete){wizard();return}
  updateNav();
  try{
    if(tab==="project"&&/^#project\/\d+$/.test(location.hash)){
      await detail(Number(location.hash.split("/")[1]),rev);return;
    }
    previousTab=Object.hasOwn(tabs,tab)?tab:"projects";
    switch(tab){
      case "watch":list(true);break;
      case "clusters":clusters();break;
      case "compare":compare();break;
      case "settings":settings();break;
      default:list(false);
    }
  }catch(e){if(rev===revision)failure(e)}
}
let dirty=false;
window.addEventListener("beforeunload",e=>{if(dirty){e.preventDefault();e.returnValue=true}});
refreshButton.onclick=()=>{
  if(!dirty||confirm(t("Discard unsaved changes?","Отменить несохранённые изменения?"))){dirty=false;reload()}
};
window.addEventListener("hashchange",()=>{
  if(dirty&&!confirm(t("Discard unsaved changes?","Отменить несохранённые изменения?"))){
    history.replaceState(null,"","#settings");return;
  }
  dirty=false;
  page=0;
  window.scrollTo(0,0);render();
});
document.querySelector(".skip").onclick=e=>{e.preventDefault();main.focus()};
reload();
