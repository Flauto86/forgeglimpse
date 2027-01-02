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
  projects: t("Projects","Проекты"), recommend:t("Recommendations","Рекомендации"), growth: t("Growth","Рост"), radar:t("Alternatives","Аналоги"), watch: t("Watchlist","Наблюдение"), compare: t("Compare","Сравнение"),
  clusters: t("Clusters","Кластеры"), queue: t("AI queue","Очередь ИИ"), settings: t("Settings","Настройки")
};
const paths = {
  radar:"M12 2a10 10 0 1 0 10 10M12 6a6 6 0 1 0 6 6M12 12l9-9M11 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0",
  projects:"M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  recommend:"M12 2l2.9 6.2L22 9.3l-5.2 5.1 1.2 7.1-6-3.4-6 3.4 1.2-7.1L2 9.3l7.1-1.1z",
  growth:"M3 18l6-7 4 4 8-10M14 5h7v7",
  watch:"M6 3h12v18l-6-4-6 4z",
  queue:"M3 5h2m4 0h12M3 12h2m4 0h5M3 19h2m4 0h5m3-7 5 4-5 4z",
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
function matchNote(reason){
  const source=reason.source==="readme"?"README":t("Project metadata","Карточка");
  return [reason.adapt?t("For adaptation","Для адаптации"):t("Direct match","Прямое совпадение"),reason.label,source,reason.terms.join(" + ")].join(" · ");
}
function licenseHint(value){
  const id=String(value||"").trim().toUpperCase();
  if(/^CC-BY-NC(?:-SA|-ND)?-\d\.\d$/.test(id))return t("Non-commercial license","Некоммерческая лицензия");
  if(/^(?:AGPL|GPL|LGPL|MPL|EPL)-\d\.\d(?:-ONLY|-OR-LATER)?$/.test(id))return t("Check copyleft obligations","Проверить обязательства копилефта");
  if(/^(?:MIT|ISC|BSD-[23]-CLAUSE|APACHE-2\.0|CC0-1\.0|UNLICENSE)$/.test(id))return t("Permissive · check terms","Разрешительная · проверить условия");
  return t("Terms unverified","Условия не установлены");
}
const unique = arr => [...new Set(arr.filter(Boolean))].sort((a,b)=>a.localeCompare(b,locale));
const selected = new Set();
const filters = {};
let state, page=0, revision=0, noticeTimer, firstScanTimer, busy=false;
let catalogTimer,catalogRequest;
const byId=new Map();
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
async function api(path,body,token="",signal) {
  const longRequest=path==="ai/connect"||path==="ai/refresh";
  const options={signal:AbortSignal.timeout(path==="profile-draft"?16*60*1000:longRequest?120000:30000)};
  if(signal&&AbortSignal.any) options.signal=AbortSignal.any([options.signal,signal]);
  if(body!==undefined) Object.assign(options,{method:"POST",headers:{"Content-Type":"application/json","X-ForgeGlimpse":"1"},body:body===null?undefined:JSON.stringify(body)});
  if(token){options.headers.Authorization="Bearer "+token;options.redirect="error"}
  const r=await fetch("/api/"+path,options);
  if(!r.ok){
    const message=t("Error ","Ошибка ")+r.status;
    const detail=path.startsWith("ai/")||path==="profile-draft"?"":" · "+(await r.text()).slice(0,200);
    throw Object.assign(Error(message+detail),{status:r.status});
  }
  return r.json();
}
function failure(e) {
  main.replaceChildren(el("div","empty",el("p","bad",t("Could not load data. ","Не удалось получить данные. ")+e.message),button(t("Try again","Повторить"),()=>reload())));
}
const catalogPath=()=>"state?compact=true";
async function reload(expectedRevision) {
  refreshButton.disabled=true;
  try{
    const next=await api(catalogPath());
    if(expectedRevision!==undefined&&revision!==expectedRevision)return;
    state=next;
    document.querySelector("footer a").textContent=t("Source code","Исходный код")+" · v"+state.version+" · AGPL-3.0";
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
  const active=nav.querySelector("[aria-current]");
  if(active&&nav.scrollWidth>nav.clientWidth){
    const a=active.getBoundingClientRect(), n=nav.getBoundingClientRect();
    if(a.left<n.left||a.right>n.right)nav.scrollLeft+=a.left-n.left+(a.width-n.width)/2;
  }
}
function reviewLabel(reason){
  if(!reason)return "";
  const key=reason.replace(/_changed$/,"");
  const field=({readme:"README",description:t("description","описание"),release_notes:t("release notes","сведения о выпуске"),changelog:t("changelog","журнал изменений")})[key]||key;
  return (reason.endsWith("_changed")?t("Content changed · ","Изменилось содержание · "):t("New evidence · ","Новые данные · "))+field;
}
function reviewNote(p){
  if(!p.review)return null;
  const parts=p.review.tasks.map(k=>k==="utility"?t("use case","применение"):t("demand","спрос")).join(", ");
  return el("span","hint review-note",reviewLabel(p.review.reason)+" · "+parts);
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
function projectPreview(p) {
  const original=p.data.description?.trim();
  if(language!=="ru")return original||"No description provided.";
  const russian=text=>{
    if(!text||/[іїєґў]/i.test(text))return false;
    const letters=text.match(/\p{L}/gu)?.length||0;
    const ru=text.match(/[а-яё]/gi)?.length||0;
    return ru>=6&&ru*2>letters;
  };
  if(russian(p.overview_ru))return p.overview_ru;
  if(russian(original))return original;
  if(russian(p.hypothesis_ru))return "Гипотеза: "+p.hypothesis_ru;
  const kind={npm:"Пакет npm",pypi:"Пакет Python",crates:"Пакет Rust",dockerhub:"Образ Docker",
    github:"Репозиторий GitHub",gitlab:"Репозиторий GitLab",huggingface:"Проект Hugging Face",hn:"Публикация Hacker News"};
  return (kind[p.source]||"Проект")+". "+(original?"Назначение ещё не переведено.":"Недостаточно данных, чтобы определить назначение.");
}
function projectRow(p) {
  const d=p.data,growth=p.score.metrics.growth_7d;
  const check=checkbox(selected.has(p.id),t("Compare ","Сравнить ")+p.name,(on,x)=>{
    if(on&&selected.size>=4){x.checked=false;show(t("You can compare up to four projects","Можно сравнить до четырёх проектов"));return}
    if(on){selected.add(p.id);byId.set(p.id,p)}else{selected.delete(p.id);byId.delete(p.id)}
    updateNav();
    document.querySelector("#comparison").replaceChildren(compareLink());
  });
  const about=el("td","",projectLink(p),el("div","desc",projectPreview(p)),el("div","meta",el("span","source",srcName(p.source)),d.license?"· "+d.license:null,"· "+date(p.first_seen)));
  if(p.search_hits?.length){
    const labels={
      name:t("name","название"),url:"URL",description:t("description","описание"),
      topics:t("topics","темы"),language:t("language","язык"),license:t("license","лицензия"),
      source:t("source","источник"),profile:t("profile","профиль"),readme:"README",
      dependencies:t("dependencies","зависимости"),release:t("release","релиз"),
      document:t("saved document","документ"),analysis:t("AI analysis","анализ ИИ")
    };
    about.append(el("div","hint",t("Found in · ","Совпадение · ")+p.search_hits.map(x=>labels[x]||x).join(", ")));
  }
  const profile=filters[route()]?.profile;
  const reason=p.score.profile_matches?.[profile];
  if(reason)about.append(el("div","hint",matchNote(reason)),el("div","hint",t("Commercial use · ","Коммерческое использование · ")+licenseHint(d.license)));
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
  function overview(){
    const run=state.runs[0];
    return el("div","",title(watched?tabs.watch:t("Project overview","Обзор проектов"),run?el("div","meta",icon("clock"),t("Scan · ","Сканирование · ")+date(run.finished_at||run.started_at),status(run.status)):null),watched?null:summary());
  }
  let header=overview();
  main.append(header);
  const run=state.runs[0];
  const rev=revision;
  const profileId=!watched&&/^#projects\/([A-Za-z0-9_-]+)$/.exec(location.hash)?.[1];
  if(profileId&&!state.profiles.some(p=>p.id===profileId)){
    main.append(empty(el("p","gap",t("Profile not found.","Профиль не найден.")),link("#projects",t("All projects","Все проекты"),"btn")));
    return;
  }
  if(!watched&&!profileId&&!state.total&&(!run||run.status==="running")){
    const current=revision;
    main.append(empty(
      el("h2","",run?t("Scanning sources","Идёт проверка источников"):t("Waiting for the first scan","Ожидаем первое сканирование")),
      el("p","hint",t("Results will appear here automatically. The first scan may take several minutes.","Результаты появятся автоматически. Первая проверка может занять несколько минут.")),
      link("#settings",t("Check sources","Проверить источники"))));
    firstScanTimer=setTimeout(()=>{if(!refreshButton.disabled)reload(current)},10000);
    return;
  }
  if(watched){
    const pending=state.facets.pending;
    if(pending.length)main.append(panel(t("Watching · waiting for first scan","В списке без снимка"),pending.map(url=>el("p","",link(url,url)))));
  }
  const k=watched?"watch":"projects";
  const f=filters[k]??={sort:state.preferences.mode==="business"?"commercial":"score"};
  if(profileId&&f.profile!==profileId){f.profile=profileId;f.matchKind=""}
  const controls=el("div","filters"),bar=el("div","row bar"),results=el("div");
  function setProfilePath(id){
    if(!watched)history.replaceState(null,"",id?"#projects/"+id:"#projects");
  }
  const reset=()=>{filters[k]=null;page=0;setProfilePath("");render()};
  const search=input("search",f.q);search.maxLength=256;search.placeholder=t("All project data","По всей базе");
  search.oninput=()=>{f.q=search.value;page=0;refresh(300)};
  controls.append(el("label","searchbox",t("Search","Поиск"),el("span","search",icon("search"),search)));
  function choose(key,label,options,all) {
    const s=select(all?[["",all],...options]:options,f[key]??"");f[key]=s.value;
    s.onchange=()=>{f[key]=s.value;if(key==="profile"){
      f.matchKind="";setProfilePath(s.value);
      page=0;render();return;
    }page=0;refresh()};
    return el("label","",label,s);
  }
  const choices=values=>unique(values).map(x=>[x,x]);
  const threshold=input("number",f.min);threshold.min=0;threshold.max=100;threshold.placeholder="0";
  threshold.oninput=()=>{f.min=threshold.value;page=0;refresh()};
  controls.append(
    choose("source",t("Source","Источник"),unique(state.facets.sources).map(s=>[s,srcName(s)]),t("All sources","Все источники")),
    choose("language",t("Language","Язык"),choices(state.facets.languages),t("All languages","Все языки")),
    choose("profile",t("Profile","Профиль"),state.profiles.map(p=>[p.id,p.title]),t("All profiles","Все профили")),
    choose("category",t("Category","Категория"),unique(state.facets.categories).map(c=>[c,categoryName(c)]),t("All categories","Все категории")),
    el("label","threshold",t("Min score","Оценка от"),threshold),button(t("Reset","Сбросить"),reset,"flat")
  );
  const hasRules=state.profiles.find(x=>x.id===f.profile)?.rules?.length;
  if(hasRules){
    controls.append(choose("matchKind",t("Match","Совпадение"),[["direct",t("Direct","Прямые")],["adapt",t("For adaptation","Для адаптации")]],t("All matches","Все совпадения")));
  }else f.matchKind="";
  const progress=el("div","profile-progress meta");
  progress.setAttribute("role","status");
  function drawProgress(){
    const info=state.profile_search?.[f.profile];
    progress.hidden=!info;
    if(info)progress.replaceChildren(profileName(f.profile),searchBadge(info),
      !watched?t("Total in catalog · ","Всего в каталоге · ")+num(info.count):"",searchHint(info));
  }
  const comparison=el("div","",compareLink());comparison.id="comparison";
  const count=el("strong");
  bar.append(el("div","flex",count,comparison),choose("sort",t("Sort by","Сортировка"),[
    ["new",t("Newest first","Сначала новые")],["score",t("Score","По оценке")],["growth",t("7-day growth","По росту за 7 дней")],["novelty",t("Novelty","По новизне")],["commercial",t("Commercial potential","По потенциалу")],["stars",t("Stars","По звёздам")]
  ]));
  let request=0;
  function refresh(delay=0){
    drawProgress();
    const id=++request;
    const stale=()=>rev!==revision||request!==id;
    clearTimeout(catalogTimer);
    catalogRequest?.abort();
    count.textContent=t("Searching…","Идёт поиск…");
    results.setAttribute("aria-busy","true");
    results.replaceChildren();
    const params=new URLSearchParams({page,page_size:pageSize,watched,sort:f.sort,
      q:f.q?.trim()||"",source:f.source,profile:f.profile,language:f.language,
      category:f.category,min:Math.min(100,Math.max(0,Number(f.min)||0)),match_kind:f.matchKind});
    if(params.get("q").split(/\s+/).length>16){
      count.textContent=t("Use up to 16 search words","Введите до 16 слов");
      results.removeAttribute("aria-busy");return;
    }
    catalogTimer=setTimeout(async()=>{
      if(stale())return;
      const controller=new AbortController();
      catalogRequest=controller;
      try{
        const data=await api("catalog?"+params,undefined,"",controller.signal);
        if(stale())return;
        page=data.page;
        const pages=Math.ceil(data.total/data.page_size);
        count.textContent=t("Results · ","Найдено ")+num(data.total);
        if(!data.total){
          const searching=f.profile&&searchPending(state.profile_search?.[f.profile]);
          const message=searching?t("Searching. Results will appear automatically.","Идёт поиск. Результаты появятся автоматически."):
            watched&&!state.watchlist.length?t("Use the bookmark icon to watch a project.","Добавьте проект в наблюдение с помощью значка закладки."):
            !state.total?t("No results yet. Check your sources in Settings.","Результатов ещё нет. Проверьте состояние источников в настройках."):
            t("No matches","Нет совпадений");
          results.replaceChildren(empty(message,state.total?el("div","",button(t("Clear filters","Сбросить фильтры"),reset)):null));return;
        }
        for(const p of data.projects)if(selected.has(p.id))byId.set(p.id,p);
        results.replaceChildren(table(["",t("Project","Проект"),t("Language","Язык"),t("Stars","Звёзды"),t("7-day growth","Рост за 7 дней"),t("Category","Категория"),t("Score","Оценка"),""],data.projects.map(projectRow),"list"));
        if(pages>1){
          const move=n=>{page=Math.max(0,Math.min(pages-1,n));refresh();controls.scrollIntoView({block:"nearest"})};
          const prev=button(t("Back","Назад"),()=>move(page-1)),next=button(t("Next","Далее"),()=>move(page+1));
          prev.disabled=page===0;next.disabled=page===pages-1;
          const jump=input("number",page+1);
          jump.className="catalog-page";jump.min=1;jump.max=pages;
          jump.setAttribute("aria-label",t("Page","Страница"));
          jump.onkeydown=e=>{
            if(e.key==="Enter"&&jump.value&&jump.reportValidity())move(Number(jump.value)-1);
          };
          results.append(el("div","row bar",el("div","flex",t("Page","Страница"),jump,t("of ","из ")+num(pages),
            button(t("Go","Перейти"),()=>{if(jump.value&&jump.reportValidity())move(Number(jump.value)-1)},"flat")),el("div","flex",prev,next)));
        }
      }catch(e){
        if(stale()||controller.signal.aborted)return;
        count.textContent=t("Search failed","Ошибка поиска");
        results.replaceChildren(empty(el("p","bad",e.message),button(t("Try again","Повторить"),()=>refresh())));
      }finally{if(!stale())results.removeAttribute("aria-busy")}
    },delay);
  }
  count.setAttribute("role","status");
  const hint=el("p","hint catalog-hint",t(
    "Search across the full catalog, including descriptions, topics, profiles, licenses, saved documents and AI notes. All words must match.",
    "Поиск по всей базе, включая описания, темы, профили, лицензии, сохранённые документы и выводы ИИ. Учитываются все слова."));
  hint.id="catalog-hint";search.setAttribute("aria-describedby",hint.id);
  refresh();main.append(el("section","panel",controls,hint,progress,bar,results));
  observeSearches(changed=>{
    if(!changed){
      if(f.profile&&searchPending(state.profile_search?.[f.profile])&&!results.hasAttribute("aria-busy")&&!results.querySelector("table"))refresh();else drawProgress();
      return;
    }
    const next=overview();
    header.replaceWith(next);header=next;
    refresh();
  });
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
  main.append(el("section","panel",table([t("Metric","Показатель"),...items.map(p=>el("div","",projectLink(p),button(t("Remove","Убрать"),()=>{selected.delete(p.id);byId.delete(p.id);render()})))],rows,"compare")));
}
async function clusters(rev){
  main.append(title(tabs.clusters,el("span","hint",t("Projects grouped by shared topics","Группы проектов с общей темой"))));
  const waiting=el("p","hint",t("Loading clusters…","Загружаем кластеры…"));
  main.append(waiting);
  const members=await api("cluster-members");
  if(rev!==revision)return;
  waiting.remove();
  const membersById=new Map(members.map(p=>[p.id,p]));
  const cards=[...state.clusters].sort((a,b)=>Date.parse(b.first_seen)-Date.parse(a.first_seen)||b.projects.length-a.projects.length).map(c=>{
    const items=c.projects.map(id=>membersById.get(id)).filter(Boolean).sort((a,b)=>b.total-a.total);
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
function documentPanel(id,{documents=[],tree}){
  const result=panel(t("Documentation and repository structure","Документация и структура репозитория"));
  const info=tree?.summary;
  if(tree){
    const labels={pending:t("Queued","В очереди"),ready:t("Indexed","Проверено"),unchanged:t("Unchanged","Без изменений"),
      partial:t("Partial index","Частичная проверка"),limited:t("API limit, waiting","Пауза по лимиту API"),
      unavailable:t("Unavailable","Нет доступа"),error:t("Request failed","Ошибка запроса"),
      missing:t("Not found","Не найдено"),invalid:t("Invalid response","Некорректный ответ"),oversize:t("Size limit","Превышен лимит размера"),unsupported:t("Unsupported address","Адрес не поддерживается")};
    result.append(el("p","hint",[labels[tree.state]||tree.state,date(tree.checked),
      t("Documents queued · ","Файлов в очереди · ")+num(tree.pending),t("Skipped · ","Пропущено · ")+num(tree.skipped)].join("  ·  ")));
  }
  if(info){
    result.append(el("p","",t("Files indexed · ","Файлов в индексе · ")+num(info.files),
      info.incomplete?t(" · Partial tree"," · Дерево получено частично"):"",
      info.paths_limited?t(" · Path list shortened"," · Список путей сокращён"):""));
    if(info.examples?.length){
      result.append(el("details","box",el("summary","",t("Relevant paths","Тематические пути")+" · "+num(info.examples.length)),
        el("p","hint",t("File names suggest relevance. Features have not been tested.","Названия файлов указывают на возможную связь с профилем. Функции не тестировались.")),
        ...info.examples.map(x=>el("p","hint",x.tags.join(", ")+" · "+x.path))));
    }
  }
  const seen=new Set();
  for(const doc of documents){
    const old=seen.has(doc.path);
    seen.add(doc.path);
    const body=el("div","hint");
    const part=el("details","box",el("summary","",[doc.path,doc.quality==="excerpt"?t("Saved excerpt","Сохранённый фрагмент"):null,
      old?t("Previous version","Предыдущая версия"):null,num(doc.size)+t(" characters"," симв."),date(doc.date)].filter(Boolean).join(" · ")),body);
    let loaded=false;
    part.ontoggle=async()=>{
      if(!part.open||loaded)return;
      loaded=true;
      body.textContent=t("Loading…","Загрузка…");
      try{
        const data=await api("project/"+id+"/documents/"+doc.id);
        body.replaceChildren(el("pre","document-body",data.body));
      }catch{
        loaded=false;
        body.textContent=t("Could not load. Reopen to retry.","Не удалось загрузить. Закройте и откройте ещё раз.");
      }
    };
    result.append(part);
  }
  if(!documents.length)result.append(el("p","hint",t("No saved documents yet.","Сохранённых документов пока нет.")));
  return result;
}
function categoryBasis(code){
  const labels={
    security:t("Serious security signals were found; verification is required.","Обнаружены серьёзные сигналы безопасности, требуется проверка."),
    incompatible_license:t("A license is on the configured deny list.","Лицензия проекта или зависимости в стоп-листе."),
    duplicate:t("README similarity and other signals suggest duplication.","Вероятное дублирование README и других признаков."),
    archived:t("The repository was archived.","Репозиторий был архивирован."),
    inactive_over_year:t("Over 365 days without observed activity.","Более 365 дней без наблюдаемой активности."),
    hype:t("Star anomaly; manipulation is not proven.","Аномалия звёзд; накрутка не доказана."),
    missing_license:t("License was missing.","Лицензия отсутствовала."),
    launch_failed:t("The recorded sandbox check failed.","Зафиксирована ошибка изолированной проверки."),
    review_now:t("Score ≥80, recent activity and growth ≥8 points; a license identifier is outside the deny list, terms unverified.","Оценка ≥80, недавние изменения и рост ≥8 баллов; указан идентификатор лицензии вне стоп-листа, условия не проверены."),
    commercial:t("Score ≥55, market signals and commercial points ≥6; demand is unproven; a license identifier is outside the deny list, terms unverified.","Оценка ≥55, признаки рынка и коммерческий потенциал ≥6 баллов; спрос не доказан; указан идентификатор лицензии вне стоп-листа, условия не проверены."),
    promising:t("Score ≥65 and observed recent activity; a license identifier is outside the deny list, terms unverified.","Оценка ≥65, наблюдаемая недавняя активность; указан идентификатор лицензии вне стоп-листа, условия не проверены."),
    utility:t("Score ≥40 and utility ≥6 points; a license identifier is outside the deny list, terms unverified.","Оценка ≥40 и польза ≥6 баллов; указан идентификатор лицензии вне стоп-листа, условия не проверены."),
    low_health:t("Score ≥20, health below 5 points.","Оценка ≥20, качество ниже 5 баллов."),
    monitor:t("Score ≥10 or a positive profile priority.","Оценка ≥10 или ненулевой приоритет профиля."),
    below_threshold:t("Score and profile priority did not reach the monitoring criteria.","Оценка и приоритет профиля не достигли критериев наблюдения.")
  };
  return Object.hasOwn(labels,code)?labels[code]:t("Category basis was not saved.","Основание категории не сохранено.");
}

function scoreExplanation(s){
  const m=s.metrics||{}, e=s.evidence_details, result=panel(t("Why shown?","Почему показано?"));
  result.setAttribute("data-score-explanation","");
  const known=t("Not saved","Не сохранено");
  const savedDate=value=>date(value)==="—"?known:date(value);
  const growth=(key,days)=>{
    const value=m[key];
    if(!Number.isFinite(value))return t("No comparable data","Нет сопоставимых данных");
    return t("Measured: ","Измерено: ")+delta(value)+
      (Number.isFinite(m["span_"+days+"d_seconds"])?t(" · interval "," · интервал ")+num(m["span_"+days+"d_seconds"]/3600)+t(" h"," ч"):"")+
      (date(m["baseline_"+days+"d"])!=="—"?t(" · baseline "," · база ")+date(m["baseline_"+days+"d"]):"");
  };
  result.append(el("p","",el("strong","",categoryName(s.category)||"—")," · ",categoryBasis(s.category_reason)),
    el("p","hint",date(s.score_as_of)==="—"?t("Calculation date was not saved.","Дата расчёта не сохранена."):
      t("Calculation date · ","Дата расчёта · ")+date(s.score_as_of)),
    el("p","hint",t("Primary observation · ","Основное наблюдение · ")+savedDate(s.evidence_as_of??s.fetched_at)),
    el("h3","",t("Saved star measurements","Сохранённые измерения звёзд")),
    facts({[t("24 hours","24 часа")]:growth("growth_1d",1),[t("7 days","7 дней")]:growth("growth_7d",7),[t("30 days","30 дней")]:growth("growth_30d",30)}),
    el("p","hint",t("Missing history does not mean zero growth or abandonment.","Отсутствие истории не означает нулевой рост или заброшенность.")));
  const points=Object.entries(s.points||{}).filter(([,v])=>Number.isFinite(v));
  const penalties=Object.entries(s.penalties||{}).filter(([,v])=>Number.isFinite(v));
  if(points.length)result.append(el("h3","",t("Saved points","Сохранённые баллы")),
    facts(Object.fromEntries(points.map(([k,v])=>[metrics[k]?.[0]||k,num(v)+(metrics[k]?"/"+metrics[k][1]:"")]))));
  const penaltyLabels={abandoned:t("Archived or inactive","Архив или неактивность"),missing_license:t("Missing license","Нет лицензии"),
    incompatible_license:t("Denied license","Лицензия в стоп-листе"),hype:t("Star anomaly","Аномалия звёзд"),
    duplicate:t("Likely duplicate","Вероятный дубликат"),security:t("Security signals","Сигналы безопасности"),
    poor_docs:t("Insufficient README","Короткий README"),launch_failed:t("Sandbox check failed","Ошибка изолированной проверки")};
  result.append(el("h3","",t("Saved penalties","Сохранённые штрафы")),
    penalties.length?facts(Object.fromEntries(penalties.map(([k,v])=>[penaltyLabels[k]||k,"−"+num(v)]))):
      el("p","hint",s.penalties&&typeof s.penalties==="object"?t("No recorded penalties","Штрафы не начислены"):known),
    el("h3","",t("Saved reasons","Сохранённые причины")),bullets(s.reasons),el("p","hint",s.unknowns));
  result.append(el("h3","",t("Evidence used for this score","Данные, использованные в оценке")));
  if(typeof s.evidence==="string"&&s.evidence)result.append(el("p","",link(s.evidence,
    t("Primary source · ","Основной источник · ")+(s.source?srcName(s.source):known))));
  if(!e||typeof e!=="object"){
    result.append(el("p","hint",t("Detailed evidence provenance was not saved for this score.","Подробное происхождение данных этой оценки не сохранено.")));
    return result;
  }
  result.append(facts({[t("Batch observed through","Последнее измерение пакета сбора")]:savedDate(e.batch_as_of),
    [t("Detailed check","Подробная проверка")]:savedDate(e.detail_as_of),
    [t("README date","Дата README")]:savedDate(e.readme_as_of),
    [t("Sandbox check","Проверка запуска")]:savedDate(e.sandbox_as_of),
    [t("Sources recorded in score","Источники, учтённые оценкой")]:Array.isArray(e.sources)?e.sources.map(srcName).join(", ")||known:known,
    [t("Observed source count","Количество учтённых источников")]:num(e.mentions)}),
    el("p","hint",t("Available historical source coverage is a lower bound, not a complete archive.","Доступное покрытие источников — нижняя граница, а не полная история.")));
  if(e.readme_present===false||e.readme_stale===true)result.append(el("p","hint",
    t("Current README was not established for this score.","Актуальный README для этой оценки не подтверждён.")));
  if(Array.isArray(e.partial_errors)&&e.partial_errors.length)result.append(el("p","hint",
    t("Partial data · ","Неполные данные · ")+e.partial_errors.join(", ")));
  if(e.sandbox_ok===true||e.sandbox_ok===false)result.append(el("p","hint",e.sandbox_ok?
    t("Recorded sandbox check passed.","Зафиксирован успешный запуск в изоляции."):
    t("Recorded sandbox check failed.","Зафиксирована ошибка запуска в изоляции.")));
  for(const [key,title] of [["downloads",t("Package downloads","Загрузки пакета")],["pulls",t("Image pulls","Скачивания образа")]]){
    const v=e[key];
    if(!v||!Number.isFinite(v.value))continue;
    result.append(el("h3","",title),facts({[t("Recorded value","Наблюдённое значение")]:num(v.value),
      [t("Source","Источник")]:v.source?srcName(v.source):known,
      [t("Subject","Объект")]:v.subject||known,[t("Observation date","Дата измерения")]:savedDate(v.as_of),
      [t("Window","Окно")]:v.window||known}));
    if(typeof v.evidence==="string"&&v.evidence)result.append(el("p","",link(v.evidence,t("Evidence link","Ссылка на данные"))));
    if(key==="downloads"&&v.window&&v.window!=="all")result.append(el("p","hint",t("Rolling window, not cumulative growth.","Скользящее окно, не накопительный прирост.")));
  }
  return result;
}

async function detail(id,rev){
  main.append(empty(t("Loading project…","Загрузка проекта…")));
  const response=await api("project/"+id);
  if(rev!==revision)return;
  const {project:p,history,analyses,sources:links}=response;
  const d=p.data,s=p.score,m=s.metrics||{};
  document.title=p.name+" · ForgeGlimpse";
  const back=routeFromDetail();
  const queueLink=link("#queue/"+p.id,[icon("queue"),tabs.queue],"btn");
  queueLink.title=t("Find in queue and change priority","Найти в очереди и изменить приоритет");
  main.replaceChildren(el("div","gap",link(back,"← "+tabs[back.slice(1)])),title(p.name,el("div","flex",watch(p,true),queueLink,link(p.url,[t("Open project","Открыть проект"),icon("arrow")],"btn primary"))));
  if(language==="en")main.append(reportNote());
  const preview=projectPreview(p);
  const overview=el("section","panel pad detail",
    el("div","row gap",el("div","flex",score(p),category(p),badge(srcName(p.source))),el("div","hint",t("Snapshot · ","Снимок · ")+date(p.last_seen))),
    el("h2","",t("Overview","Что делает")),el("p","",preview),
    language==="ru"&&p.overview_ru===preview?el("p","hint",({description:"По описанию",readme:"По фрагменту README",metadata:"Только по метаданным"}[p.overview_basis]||"По источнику")+" · вывод модели, не проверка запуском"):null,
    language==="ru"&&d.description&&d.description.trim()!==preview?el("details","box",el("summary","","Оригинал описания"),el("p","",d.description)):null,
    el("div","box",facts({[t("Age in days","Возраст, дней")]:num(m.age_days),[t("Language","Язык")]:d.language,[t("License","Лицензия")]:d.license,[t("Stars","Звёзды")]:num(d.stars),[t("Last 24 hours","За 24 часа")]:delta(m.growth_1d),[t("Last 7 days","За 7 дней")]:delta(m.growth_7d),[t("Last 30 days","За 30 дней")]:delta(m.growth_30d),[t("Last commit","Последний коммит")]:date(d.last_commit_at),[t("Active contributors","Активные авторы")]:num(d.active_contributors),[t("Release","Релиз")]:d.release,[t("Release date","Дата релиза")]:date(d.last_release_at),[t("Forks","Форки")]:num(d.forks),[t("Package downloads","Загрузки пакета")]:num(d.downloads),[t("Docker pulls","Скачивания образа")]:num(d.pulls),[t("Open issues","Открытые задачи")]:num(d.issues),[t("Open PRs","Открытые PR")]:num(d.prs)})),
    el("p","box",el("strong","",t("Profiles · ","Профили · ")),profileList(p))
  );
  if(s.profile_matches){
    overview.append(el("h3","",t("Matching criteria","Почему проект попал в профиль")),
      ...Object.entries(s.profile_matches).map(([id,reason])=>el("p","",link("#projects/"+id,profileName(id))," · ",matchNote(reason))),
      el("p","hint",t("Matches reflect claims in the catalog, not tested capabilities.","Основание — описание проекта. Функции требуют проверки.")),
      el("h3","",t("Commercial use","Коммерческое использование")),
      el("p","",licenseHint(d.license)," · ",link(p.url,d.license||t("Project page","Страница проекта"))," · ",date(p.last_seen)),
      el("p","hint",t("Preliminary license identifier only. Check code, weights, datasets, media and dependencies separately.","Предварительно по идентификатору лицензии на дату наблюдения. Условия для кода, весов, данных, медиа и зависимостей нужно проверять отдельно.")));
  }
  if(d.partial_errors?.length)overview.append(el("p","hint",t("Missing data · ","Неполные данные · ")+d.partial_errors.join(", ")));
  if(d.detail_as_of)overview.append(el("p","hint",t("Last detailed check · ","Последняя подробная проверка · ")+date(d.detail_as_of)));
  if(d.readme_stale===true)overview.append(el("p","hint",t("Saved README excerpt is stale; it does not establish the current revision.","Сохранённый фрагмент README устарел и не подтверждает текущую версию.")));
  const rationale=scoreExplanation(s);
  const usefulness=panel(t("Novelty assessment","Что нового"),el("p","",s.novelty),s.nearest?el("p","",t("Similar project · ","Похожий проект · "),link(s.nearest.url,s.nearest.name)):null,
    el("h3","",t("Practical use","Практическая польза")),el("p","",s.utility),el("h3","",t("Commercial potential","Коммерческий потенциал")),el("p","",s.commercial),
    el("h3","",t("Risks","Риски")),bullets(s.risks),el("h3","",t("Next checks","Что проверить")),bullets(s.checks));
  if(d.findings?.length)usefulness.append(el("details","box",el("summary","",t("Security findings · ","Замечания безопасности · ")+d.findings.length),bullets(d.findings.map(x=>[x.severity,x.kind,x.detail].filter(Boolean).join(" · ")))));
  const total=x=>x.score?.total??x.score;
  const historyTable=table([t("Date","Дата"),t("Stars","Звёзды"),t("Score","Оценка"),t("Category","Категория"),t("Rationale","Обоснование")],[...history].reverse().map(x=>el("tr","",
    el("td","",date(x.fetched_at)),el("td","",num(x.stars)),el("td","",num(total(x))),
    el("td","",categoryName(x.score?.category)||"—"),el("td","",x.score?.reasons?el("details","",el("summary","",t("Reasons","Причины")),
      el("p","hint",categoryBasis(x.score.category_reason)),
      el("p","hint",date(x.score.score_as_of)==="—"?t("Calculation date was not saved.","Дата расчёта не сохранена."):t("Calculation date · ","Дата расчёта · ")+date(x.score.score_as_of)),bullets(x.score.reasons)):"—")
  )));
  const architecture=architecturePanel(p,rev);
  main.append(...(location.hash.startsWith("#architecture/")?[architecture,overview]:[overview,architecture]),...(response.tree||response.documents?.length?[documentPanel(id,response)]:[]),el("div","grid detail",rationale,usefulness),
    panel(t("History","История наблюдений"),el("div","grid box",chart(history,t("Stars","Звёзды"),x=>x.stars),chart(history,t("Score","Оценка"),total)),el("div","history",historyTable)));
  const qualityLabel={
    insufficient:t("Insufficient evidence · generation skipped","Недостаточно данных · без генерации"),
    screened:t("Automated checks passed","Пройдены автоматические проверки"),
    flagged:t("Previous analysis · needs review","Прежний разбор · требует проверки"),
    current:t("Current source snapshot · not tested","По текущим данным · без проверки запуском"),
    stale:t("Older source snapshot","Данные проекта изменились"),
    legacy:t("Previous analysis","Прежний разбор")
  };
  if(analyses.length)main.append(panel(t("Analysis","Анализ модели"),analyses.map(a=>el("details","box",
    el("summary","",[({overview_ru:t("Russian overview","Разбор проекта"),utility:t("Use case","Применение"),commercial:t("Demand","Спрос")})[a.task]||a.task,qualityLabel[a.quality],reviewLabel(a.review_reason),a.quality==="insufficient"?null:a.model,date(a.created_at)].filter(Boolean).join(" · ")),
    Object.entries(a.result).map(([k,v])=>el("p","",el("strong","",({audience:t("Audience","Для кого"),application:t("Example use","Применение"),integration:t("Integration effort","Трудоёмкость внедрения"),alternatives:t("Alternatives","С чем сравнить"),risks:t("Risks and licensing","Риски и лицензия"),inference:a.quality==="screened"||a.quality==="insufficient"?t("Source","Источник"):t("Inference","Вывод"),hypothesis:t("Hypothesis","Гипотеза"),unknown:t("Unknown","Неизвестно"),checks:t("Checks","Проверить")})[k]||k," · "),typeof v==="string"?v:JSON.stringify(v)))
  ))));
  main.append(panel(t("Latest saved sources","Последние сохранённые источники"),
    el("p","hint",t("These observations can be newer than the score; they do not prove they contributed to it.","Эти наблюдения могут быть новее оценки; это не означает, что они использованы в расчёте.")),
    links.length?links.map(x=>el("p","",link(x.evidence,[srcName(x.source)," · ",date(x.fetched_at)," ↗"]),x.subject?el("span","hint"," · "+x.subject):null)):
      el("p","hint",t("No saved source rows.","Сохранённых строк источников нет."))));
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
      el("p","hint",t("Default for tasks without a model selected in AI connections.","Для задач без отдельной модели в разделе «ИИ-подключения».")),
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
  const ai=aiConnections(form.setDraft,true);
  const defaults=new Map([["Local AI","Локальный ИИ"],["Music technology","Музыкальные технологии"],["Self-hosting","Сервисы на своём сервере"]]);
  for(const p of state.profiles){
    const name=t(p.title,defaults.get(p.title)||p.title);
    interests.append(el("label","switch interest",checkbox(true,name,on=>toggle(selectedIds,p.id,on)),
      el("span","",el("strong","",name),el("span","hint",p.keywords.slice(0,3).join(", ")))));
  }
  const steps=[
    panel(t("What interests you?","Что вам интересно?"),
      el("p","hint gap",t("Start with ready-made search profiles or clear all topics for global discovery only. Or add a new profile below.","Выберите готовые профили поиска или снимите все флажки для общего поиска. Свой профиль можно добавить ниже.")),
      el("label","lang-field",t("Interface language","Язык интерфейса"),languageSelect),interests,
      el("details","ai-start",el("summary","",aiLabel),ai.view),form.view),
    panel(t("How should we search?","Как искать проекты?"),controls.mode,
      el("h3","box",t("Sources","Источники")),
      el("p","hint",t("Choose at least one. These sources apply to all profiles.","Выберите хотя бы один источник. Этот список общий для всех профилей.")),sourceOptions(enabled)),
    panel(t("Optional integrations","Дополнительные возможности"),controls.integrations)
  ];
  let step=0;
  const count=badge("","info");
  const back=button(t("Back","Назад"),()=>{step--;draw()});
  const next=button("",()=>{
    if(step===0&&(!ai.ready()||!form.validate()))return;
    if(step===0){form.disconnect();ai.clearSecrets()}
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
const profileKeys=["id","title",...termKeys,...Object.keys(ranges),"sources","rules"];
const byteLength=value=>new TextEncoder().encode(value).length;
const invalidProfile=t("Check the name, unique ID (A–Z, a–z, digits, - or _), keywords, sources and ranges.","Проверьте название, уникальный код из латинских букв, цифр, дефиса или подчёркивания, ключевые слова, источники и диапазоны.");
const profileLimit=t("You can have up to 100 profiles.","Можно добавить до 100 профилей.");

function validRules(rules){
  const terms=g=>Array.isArray(g)&&g.length<=150&&g.every(x=>typeof x==="string"&&x.trim()&&byteLength(x)<=160);
  return rules===undefined||Array.isArray(rules)&&rules.length<=30&&rules.every(r=>
    r&&typeof r.label==="string"&&r.label.trim()&&byteLength(r.label)<=256&&Array.isArray(r.all)&&
    r.all.length&&r.all.length<=8&&r.all.every(g=>terms(g)&&g.length)&&terms(r.none??[])&&
    (r.adapt===undefined||typeof r.adapt==="boolean"));
}
function validProfile(p){
  return p&&validRules(p.rules)&&typeof p.id==="string"&&/^[A-Za-z0-9_-]{1,50}$/.test(p.id)&&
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

const aiLabel=t("AI connections","ИИ-подключения");
const aiNames={
  chatgpt:"ChatGPT",openrouter:"OpenRouter",ollama:t("Ollama · local","Ollama · локально"),
  openai:"OpenAI API",anthropic:"Claude · Anthropic",compatible:t("OpenAI-compatible API","Совместимый с OpenAI API")
};
const aiTasks={
  draft:t("Profile draft","Черновик профиля"),utility:t("Project analysis","Анализ проектов"),
  commercial:t("Commercial potential","Коммерческий потенциал"),digest:t("Daily Telegram digest","Ежедневный обзор в Telegram")
};
const useChatGPT=()=>el("div","flex hint plan-usage",t("Using ChatGPT plan","Используется тариф ChatGPT"),
  link("https://chatgpt.com/settings/usage",t("Manage usage","Управление расходами и лимитами")));
function welcomeChatGPT(){
  const dialog=el("dialog","ai-welcome",
    el("h2","",t("You’re using your ChatGPT plan","Вы используете тариф ChatGPT")),
    el("p","",t("Eligible requests use your ChatGPT plan or credit balance. Review usage and adjust limits in ChatGPT settings.",
      "Поддерживаемые запросы расходуют лимиты тарифа ChatGPT или кредиты. Проверить расход и изменить лимиты можно в настройках ChatGPT.")),
    useChatGPT(),button(t("Got it","Понятно"),()=>dialog.close(),"primary"));
  dialog.setAttribute("aria-label","ChatGPT");
  dialog.onclose=()=>dialog.remove();
  document.body.append(dialog);
  dialog.showModal();
}

// Keep this editor independent of unsaved searches, profile imports and scanner preferences.
function aiConnections(onDraft,wizardMode=false){
  const view=el("div","ai-connections");
  const message=el("div","hint");
  message.setAttribute("role","status");
  const providers=el("div","ai-providers"),tasks=el("div","box ai-tasks");
  const controls=el("div","",providers,tasks);
  const info=el("p","hint",t(
    "Optional. Connections and model choices are saved separately. Credentials are encrypted locally and excluded from profile exports. Sign in on the computer running ForgeGlimpse.",
    "Подключения необязательны и сохраняются отдельно. Ключи шифруются на этом компьютере и не попадают в экспорт профилей. Входите на том же компьютере, где запущен ForgeGlimpse."));
  view.append(info,message,controls);
  view.oninput=e=>e.stopPropagation();
  let data,edits={},working=false,changed=false;
  const saved=provider=>data.connections.find(c=>c.provider===provider);
  const changedMessage=t("Save model choices or discard them first.","Сначала сохраните выбор моделей или отмените изменения.");
  function note(text,error=false){
    message.className=error?"bad":"hint";
    message.replaceChildren(text);
    if(error)message.scrollIntoView({block:"nearest"});
  }
  function clearSecrets(){
    for(const field of view.querySelectorAll('input[type="password"]'))field.value="";
  }
  async function load(){
    data=await api("ai");
    edits=structuredClone(data.routes);
    if(!view.isConnected)return;
    changed=false;
    unsavedModels=false;
    providers.replaceChildren(...Object.keys(aiNames).map(card));
    drawTasks();
    onDraft(data.routes.draft);
  }
  async function run(action,failure){
    if(working)return;
    working=true;controls.inert=true;
    note(t("Please wait…","Подождите…"));
    try{
      const result=await action();
      if(!view.isConnected)return;
      await load();
      note(result||"");
      if(result&&view.isConnected&&message.getBoundingClientRect().bottom<0)show(t("AI connections updated.","ИИ-подключения обновлены."));
    }catch{
      note(failure,true);
      message.append(" ",button(t("Reload connections","Обновить подключения"),refresh,"flat"));
    }finally{
      working=false;controls.inert=false;
    }
  }
  function refresh(){
    if(changed&&!confirm(t("Discard unsaved model choices?","Отменить несохранённый выбор моделей?")))return;
    run(()=>Promise.resolve(""),t("Cannot load connections. Check the app and retry.","Не удалось загрузить подключения. Проверьте приложение и повторите попытку."));
  }
  function ready(){
    if(working){show(t("Wait for the connection check to finish.","Дождитесь завершения проверки подключений."),true);return false}
    if(changed){show(changedMessage,true);tasks.scrollIntoView({block:"nearest"});return false}
    return true;
  }
  function update(op,provider,endpoint,token){
    if(!ready())return;
    const name=aiNames[provider];
    if(op==="disconnect"&&!confirm(t("Disconnect ","Отключить ")+name+t(
      "? Assigned tasks return to their defaults. This removes local credentials.",
      "? Для назначенных задач вернутся исходные настройки. Локальные ключи будут удалены.")))return;
    if(op==="forget"&&!confirm(t("Forget the saved ChatGPT registration on this computer?","Забыть сохранённую регистрацию ChatGPT на этом компьютере?")))return;
    const success={
      connect:t("Connected. Choose a model for each task below.","Подключено. Выберите модели для задач ниже."),
      disconnect:t("Disconnected.","Подключение удалено."),
      refresh:t("Model list updated.","Список моделей обновлён."),
      forget:t("Registration removed. You can sign in with another account.","Регистрация удалена. Можно войти с другим аккаунтом.")
    };
    const failure=op==="connect"&&provider==="ollama"?t("Cannot reach Ollama. Start the local service, then retry.","Ollama недоступна. Запустите локальный сервис и повторите попытку."):
      op==="connect"?t("Check the key, endpoint and model access. Try again.","Проверьте ключ, адрес и доступ к моделям. Повторите попытку."):
      t("Operation failed. Check the connection and reload its status.","Операция не выполнена. Проверьте подключение и обновите статус.");
    run(async()=>{
      const response=await api("ai/"+op,{provider,endpoint},token);
      clearSecrets();
      if(op==="disconnect"&&provider==="chatgpt"&&response.remote_revoked===false)
        return el("span","",t("Disconnected locally. Remote revocation was not confirmed. Review access in ","Отключено локально. Отзыв доступа на сервере не подтверждён. Проверьте доступ в "),link("https://chatgpt.com/settings/usage",t("ChatGPT settings","настройках ChatGPT")));
      return op==="disconnect"&&provider==="openrouter"?
        el("span","",success.disconnect+" ",link("https://openrouter.ai/settings/keys",t("Review or revoke the key on OpenRouter","Проверить или отозвать ключ в OpenRouter"))):
        success[op];
    },failure);
  }
  function login(provider){
    if(!ready())return;
    const tab=window.open("about:blank","_blank");
    if(tab)tab.opener=null;
    run(async()=>{
      let opened=false;
      try{
        const {url,state}=await api("ai/login",{provider});
        const target=new URL(url,location.origin);
        const local=new URL(location.origin);local.hostname="127.0.0.1";
        if((target.origin!==local.origin&&target.origin!==location.origin)||target.username||target.password||
          !target.pathname.startsWith("/auth/start/")||!state)throw Error();
        if(!view.isConnected)return;
        const retry=el("a","",t("Open sign-in page","Открыть страницу входа"));
        retry.href=target.href;retry.target="_blank";retry.rel="noopener noreferrer";
        if(tab&&!tab.closed){tab.location.replace(target.href);opened=true}
        const until=Date.now()+600000;
        let cancel=false;
        note(el("div","flex",t("Complete sign-in in the new tab.","Завершите вход в новой вкладке."),opened?null:retry,
          button(t("Stop waiting","Перестать ждать"),()=>{cancel=true},"flat")));
        while(Date.now()<until&&view.isConnected){
          await new Promise(resolve=>setTimeout(resolve,2000));
          if(!view.isConnected)return;
          if(cancel)return el("div","flex",t("Stopped waiting.","Ожидание остановлено."),button(t("Reload connections","Обновить подключения"),refresh,"flat"));
          const result=await api("ai/login/"+encodeURIComponent(state));
          if(result.status==="pending")continue;
          if(result.status!=="connected")throw Error();
          if(result.welcome&&provider==="chatgpt"&&view.isConnected)welcomeChatGPT();
          return t("Connected. Choose models below.","Подключено. Выберите модели ниже.");
        }
        throw Error();
      }finally{if(!opened&&tab)tab.close()}
    },t("Sign-in failed or expired. Check consent and network access, then try again.","Вход не удался или истекло время ожидания. Проверьте разрешения и сеть, затем повторите попытку."));
  }
  function keyForm(provider){
    const endpoint=input("url","");
    endpoint.placeholder="https://example.org/v1";
    const key=input("password","");
    key.maxLength=1024;key.autocomplete="off";key.spellcheck=false;
    const connect=button(t("Connect and save","Подключить и сохранить"),()=>{
      let url;
      if(provider==="compatible"){
        try{
          const value=new URL(endpoint.value);
          if(value.protocol!=="https:"||value.username||value.password||value.search||value.hash||!value.pathname.replace(/\/$/,"").endsWith("/v1"))throw Error();
          url=value.href.replace(/\/$/,"");
        }catch{show(t("Enter an HTTPS endpoint ending in /v1 without keys or query parameters.","Укажите HTTPS-адрес с окончанием /v1 без ключей и параметров."),true);endpoint.focus();return}
      }
      const token=key.value.trim();
      if(!/^[!-~]+$/.test(token)){show(t("Check the API key.","Проверьте API-ключ."),true);key.focus();return}
      if(url&&!confirm(t("Send this key and future requests to ","Отправлять ключ и последующие запросы на ")+url+"?"))return;
      update("connect",provider,url,token);
      key.value="";
    });
    return el("details","ai-key",el("summary","",t("Connect with API key","Подключить по API-ключу")),
      provider==="compatible"?el("label","",t("Endpoint","Адрес API"),endpoint):null,
      el("label","",t("API key","API-ключ"),key),connect);
  }
  function card(provider){
    const connection=saved(provider);
    const card=el("section","ai-card",el("div","row",el("h3","",aiNames[provider]),
      connection?badge(t("Connected","Подключено"),"good"):null));
    if(connection){
      const n=connection.models.length;
      card.append(el("p","hint",n?t("Models available · ","Доступно моделей · ")+n:
        t("No compatible models. Check access and refresh.","Нет совместимых моделей. Проверьте доступ и обновите список.")));
      if(provider==="compatible")card.append(el("p","hint",connection.endpoint));
      if(provider==="chatgpt")card.append(useChatGPT());
      card.append(el("div","flex",button(t("Refresh models","Обновить модели"),()=>update("refresh",provider)),
        button(t("Disconnect","Отключить"),()=>update("disconnect",provider),"danger")));
    }else if(provider==="chatgpt"){
      const signIn=button(t("Continue with ChatGPT","Продолжить с ChatGPT"),()=>login(provider),"ai-login");
      signIn.setAttribute("data-oai-siwc-button","");
      card.append(el("p","hint",t("Eligible requests use your ChatGPT plan or credit balance.","Для поддерживаемых запросов используются лимиты тарифа ChatGPT или кредиты.")),signIn);
      if(data.saved_chatgpt)card.append(button(t("Forget registration to switch accounts","Забыть регистрацию для смены аккаунта"),()=>update("forget",provider),"flat"));
    }else if(provider==="ollama"){
      card.append(el("p","hint",t("Discover installed models without an API key.","Поиск установленных моделей без API-ключа.")),
        button(t("Find local models","Найти локальные модели"),()=>update("connect",provider)));
    }else{
      if(provider==="openrouter")card.append(button(t("Sign in to OpenRouter","Войти в OpenRouter"),()=>login(provider)));
      card.append(keyForm(provider));
    }
    return card;
  }
  function drawTasks(){
    const entries=data.connections.map(({provider})=>[provider,aiNames[provider]]);
    tasks.replaceChildren(el("h3","",t("Models by task","Модели по задачам")));
    if(!entries.length){
      tasks.append(el("p","hint",t("Connect a provider to assign models. You can always create a profile manually.","Подключите сервис, чтобы назначить модели. Профиль всегда можно заполнить вручную.")));
      return;
    }
    tasks.append(el("p","hint",t(
      "Project and commercial analysis run automatically during scans up to the configured project limit. Each assignment overrides that task’s default model. Unassigned tasks keep the TOML and Ollama settings. The digest requires daily Telegram notifications.",
      "Анализ проектов и коммерческого потенциала запускается автоматически при сборе в пределах лимита проектов. Выбранная модель заменяет исходную для этой задачи. Без назначения действуют настройки TOML и Ollama. Для обзора нужны ежедневные уведомления Telegram.")));
    if(wizardMode)tasks.append(el("p","hint",t("Automatic scans start after you finish setup.","Автоматический сбор начнётся после завершения настройки.")));
    const save=button(t("Save model choices","Сохранить выбор моделей"),saveRoutes,"primary");
    const undo=button(t("Discard changes","Отменить выбор"),()=>{
      edits=structuredClone(data.routes);unsavedModels=changed=false;drawTasks();
    });
    const updateButtons=()=>{save.disabled=undo.disabled=!changed};
    for(const [task,label] of Object.entries(aiTasks)){
      const provider=select([["",t("Default","По умолчанию")],...entries],edits[task]?.provider||"");
      const model=select([],"");
      const plan=useChatGPT();
      function populate(selected){
        const models=saved(provider.value)?.models||[];
        const placeholder=!provider.value?"—":models.length?t("Select a model","Выберите модель"):t("No available models","Моделей нет");
        model.replaceChildren(new Option(placeholder,""));
        for(const name of models)model.add(new Option(saved(provider.value)?.labels?.[name]||name,name));
        if(models.includes(selected))model.value=selected;
        else if(selected)model.options[0].textContent=selected+t(" · unavailable"," · недоступна");
        model.disabled=!models.length;
        plan.hidden=provider.value!=="chatgpt";
      }
      function assign(){
        if(provider.value)edits[task]={provider:provider.value,model:model.value};
        else delete edits[task];
        unsavedModels=changed=true;updateButtons();
      }
      provider.onchange=()=>{populate("");assign()};
      model.onchange=assign;
      populate(edits[task]?.model);
      tasks.append(el("div","ai-task",el("strong","",label),
        el("label","",t("Provider","Сервис"),provider),el("label","",t("Model","Модель"),model),plan));
      provider.setAttribute("aria-label",label+t(" · provider"," · сервис"));
      model.setAttribute("aria-label",label+t(" · model"," · модель"));
    }
    updateButtons();
    tasks.append(el("p","hint",t("Cloud services may charge for requests or use plan credits. Review your choices before saving.",
      "Облако может списывать деньги или расходовать лимиты подписки. Проверьте назначения перед сохранением.")),el("div","flex",save,undo));
  }
  function saveRoutes(){
    const review=[];
    let cloud=false,automatic=false;
    for(const [task,label] of Object.entries(aiTasks)){
      const choice=edits[task];
      if(!choice)continue;
      const {provider,model}=choice;
      if(!model||!saved(provider)?.models.includes(model)){
        show(label+t(" · choose an available model"," · выберите доступную модель"),true);return;
      }
      review.push(label+" → "+aiNames[provider]+" · "+model);
      if(provider!=="ollama"){
        cloud=true;
        if(task!=="draft")automatic=true;
      }
    }
    if(cloud){
      const warning=automatic?t("The selected cloud services will receive project data automatically during scans or daily Telegram reports. Requests may use credits or incur charges.",
        "Выбранные облачные сервисы будут автоматически получать данные проектов при сборе или для ежедневного обзора Telegram. Запросы расходуют лимиты или могут быть платными."):
        t("You will confirm cloud drafts before sending. Charges or usage limits may apply.",
          "Для отправки черновика в облако потребуется подтверждение. Возможны списания или расход лимитов.");
      if(!confirm([warning,...review,t("Save these choices?","Сохранить этот выбор?")].join("\n\n")))return;
    }
    run(async()=>{
      await api("ai/routes",{routes:edits,confirm_cloud:cloud});
      return t("Model choices saved.","Выбор моделей сохранён.");
    },t("Could not save models. Check connections and retry.","Не удалось сохранить выбор. Проверьте подключения и повторите попытку."));
  }
  refresh();
  return {view,ready,clearSecrets};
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
  let sessionKey="",model="",savedDraft;
  function setDraft(route){
    const old=provider.querySelector('[value="saved"]');
    const auto=provider.value==="saved"||!provider.value;
    old?.remove();
    savedDraft=route;
    if(route){
      const title=t("Saved · ","Сохранено · ")+aiNames[route.provider]+" · "+route.model;
      provider.add(new Option(title,"saved"),1);
    }
    if(auto&&!provider.disabled){provider.value=route?"saved":"";provider.onchange()}
  }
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
    if(provider.value==="saved"){
      model=savedDraft.model;
      generate.disabled=!model;
      const {provider:name}=savedDraft;
      connection.append(el("strong","",aiNames[name]+" · "+model));
      if(name==="chatgpt")connection.append(useChatGPT());
    }else if(provider.value==="ollama"){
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
    const saved=provider.value==="saved";
    const service=saved?savedDraft?.provider:provider.value;
    if(!service)return;
    const cloud=service!=="ollama";
    if(cloud){
      if(!saved&&!sessionKey)return;
      if(!confirm(t("Send this description to ","Отправить описание в ")+aiNames[service]+" · "+model+
        t("? Charges or plan limits may apply.","? Возможны списания или расход лимитов.")+"\n\n"+text))return;
      payload.confirm_cloud=true;
      if(!saved)payload.provider=service;
    }
    if(saved)payload.connection=service;
    lock(true);
    status.textContent=cloud?t("Creating draft…","Создаём черновик…"):t("Waiting for Ollama. This may take several minutes.","Ожидаем ответ Ollama. Это может занять несколько минут.");
    try{
      const draft=await api("profile-draft",payload,saved?"":sessionKey);
      if(!generate.isConnected)return;
      if(!validProfile(draft))throw Error(invalidProfile);
      status.textContent="";
      if(append(profileData(draft))){
        show(t("Review the draft before saving.","Проверьте черновик перед сохранением."));
        description.value="";
        provider.value="";reset();view.open=false;
      }
    }catch(error){
      if(service==="chatgpt"&&error.status===429){
        status.replaceChildren(t("ChatGPT usage limit reached. ","Лимит ChatGPT исчерпан. "),link("https://chatgpt.com/settings/usage",t("Manage usage","Управление расходами и лимитами"),"btn primary"));
      }else if(error.status===401){
        status.textContent=t("Reconnect your provider or create a profile manually.","Подключите сервис заново или заполните профиль вручную.");
      }else status.textContent=t("Draft failed. Check the model, quota and connection. Retry or create the profile manually.","Черновик не получен. Проверьте модель, лимиты и подключение. Повторите попытку или заполните профиль вручную.");
    }finally{
      lock(false);
      if(saved&&(!provider.value||!savedDraft||service!==savedDraft.provider||model!==savedDraft.model))setDraft(savedDraft);
    }
  },"primary");
  generate.disabled=true;
  const view=el("details","box draft",
    el("summary","",t("Create from a description · AI optional","Создать по описанию с помощью ИИ")),
    el("label","",t("Provider","Сервис"),provider),connection,
    el("label","",t("What should ForgeGlimpse look for?","Что должен искать ForgeGlimpse?"),description),
    el("p","hint",t("Leave out passwords and private data. This does not turn on automatic AI analysis.","Не вводите пароли и личные данные. Автоматический ИИ-анализ проектов останется без изменений.")),
    status,el("div","flex",generate));
  view.oninput=e=>e.stopPropagation();
  function resetService(){
    provider.value=savedDraft?"saved":"";
    provider.onchange();
  }
  return {view,setDraft,disconnect:resetService,working:()=>provider.disabled};
}

let searchTimer,selectedProfileId;
const searchPending=info=>info?.status==="queued"||info?.status==="running";
function searchBadge(info){
  switch(info.status){
    case "queued":return badge(t("Queued","В очереди"),"info");
    case "running":return badge(t("Searching…","Идёт поиск…"),"info");
    case "idle":return badge(info.last_scan?t("Scheduled","По расписанию"):t("Waiting","Ожидает проверки"));
    case "disabled":return badge(t("Paused","Приостановлено"),"warn");
    default:return status(info.status);
  }
}
function searchHint(info){
  if(info.status==="disabled")return t("Enable at least one source used by this profile.","Включите хотя бы один источник из списка профиля.");
  const sources=info.failed_sources?.map(srcName).join(", ");
  const errors=info.errors?t(" Errors · "," Ошибок · ")+num(info.errors)+(sources?" ("+sources+")":""):"";
  if(info.status==="failed")return t("Search failed. Try again later.","Поиск не удался. Повторите попытку позже.")+errors;
  if(info.status==="partial")return t("Some requests failed. Try again later.","Часть запросов не удалась. Повторите поиск позже.")+errors;
  return "";
}
// Refresh just the status and project data. Rebuilding the settings view would
// discard unsaved profile fields, provider credentials and model selections.
function observeSearches(draw){
  const current=revision;
  let version=0,offline=false;
  function schedule(delay){
    if(current!==revision)return;
    const request=++version;
    const stale=()=>current!==revision||request!==version;
    clearTimeout(searchTimer);
    searchTimer=setTimeout(async()=>{
      if(stale())return;
      try{
        const info=await api("profile-search");
        if(stale())return;
        const changed=Object.entries(info).some(([id,value])=>{
          const old=state.profile_search?.[id];
          return old?.count!==value.count||old?.last_scan!==value.last_scan||searchPending(old)&&!searchPending(value);
        });
        const updated=changed||Object.entries(info).some(([id,v])=>v.status!==state.profile_search?.[id]?.status||v.next_scan!==state.profile_search?.[id]?.next_scan);
        if(changed){
          const {facets,profile_search,status,runs,total,today,watchlist}=await api(catalogPath());
          if(stale())return;
          Object.assign(state,{facets,profile_search,status,runs,total,today,watchlist});
        }else state.profile_search=info;
        if(updated)draw(changed);
        offline=false;
      }catch{
        if(stale())return;
        if(!offline)show(t("Search status unavailable. Retrying automatically.","Статус поиска недоступен. Повторим запрос автоматически."),true);
        offline=true;
      }
      schedule(offline?10000:Object.values(state.profile_search||{}).some(searchPending)?2500:30000);
    },delay);
  }
  schedule(1000);
  return ()=>schedule(0);
}

function profileEditor(profiles,prefs,reserved=[],enabled){
  const menu=el("div","profiles"),editor=el("div");
  const stats=el("div","profile-search");
  const summary=el("div","flex");
  summary.setAttribute("role","status");
  const dates=el("dl"),note=el("p","hint");
  const pending=new Set();
  let currentProfile;
  const find=button([icon("search"),t("Search now","Искать сейчас")],async()=>{
    const id=currentProfile.id;
    pending.add(id);
    drawSearches();
    try{
      await api("profile-search/"+encodeURIComponent(id),null);
      if(!stats.isConnected)return;
      if(state.profile_search[id])state.profile_search[id].status="queued";
    }catch(e){
      show(e.status===404?t("Profile not found. Refresh settings.","Профиль не найден. Обновите настройки."):
        t("Could not start this search. Check enabled sources and try again.","Не удалось запустить поиск. Проверьте включённые источники и повторите попытку."),true);
    }finally{
      pending.delete(id);
      if(stats.isConnected){drawSearches();poll()}
    }
  });
  const results=button(t("Show projects","Показать проекты"),()=>{
    location.hash="#projects/"+currentProfile.id;
  },"flat");
  stats.append(summary,dates,el("div","flex",find,results),note);
  function drawSearches(){
    if(!state.setup_complete||!currentProfile)return;
    const saved=state.profiles.find(p=>p.id===currentProfile.id);
    const info=saved&&state.profile_search?.[saved.id];
    const edited=!saved||JSON.stringify(profileData(saved))!==JSON.stringify(profileData(currentProfile));
    for(const [index,p] of profiles.entries()){
      const count=menu.children[index].querySelector("small");
      const entry=state.profile_search?.[p.id];
      count.hidden=!Number.isFinite(entry?.count);
      if(!count.hidden){
        count.textContent=num(entry.count);
        count.className=searchPending(entry)?"badge info":"badge";
      }
    }
    dates.hidden=summary.hidden=find.hidden=results.hidden=!info;
    const sourcesEdited=enabled&&(enabled.size!==state.sources.length||state.sources.some(k=>!enabled.has(k)));
    if(info){
      const stat=(name,value)=>el("div","",el("dt","",name),el("dd","",date(value)));
      summary.replaceChildren(el("strong","",t("Matching projects · ","Найдено проектов · ")+num(info.count)),searchBadge(info));
      dates.replaceChildren(stat(t("Last check","Последняя проверка"),info.last_scan),stat(t("Next check (estimated)","Следующая проверка, примерно"),info.next_scan));
      find.disabled=edited||sourcesEdited||pending.has(saved.id)||searchPending(info)||info.status==="disabled";
      results.disabled=edited;
    }
    if(edited)note.textContent=t("Save settings to check the catalog and start a search.","Сохраните настройки, чтобы проверить каталог и начать поиск.");
    else if(sourcesEdited)note.textContent=t("Save your source selection before searching.","Перед поиском сохраните выбор источников.");
    else if(!info)note.textContent=t("Search status unavailable. Refresh settings.","Статус поиска недоступен. Обновите настройки.");
    else note.textContent=searchHint(info);
    note.hidden=!note.textContent;
  }
  const poll=state.setup_complete?observeSearches(drawSearches):null;
  editor.oninput=editor.onchange=drawSearches;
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
    menu.replaceChildren(...profiles.map((p,index)=>{
      const label=el("span","",p.title||p.id||t("New profile","Новый профиль"));
      const count=el("small");
      count.setAttribute("aria-hidden","true");
      count.hidden=true;
      const item=button([label,count],()=>edit(index),i===index?"active":"");
      item.setAttribute("aria-pressed",String(i===index));
      return item;
    }));
    editor.replaceChildren();
    const p=currentProfile=profiles[i];
    if(state.setup_complete)selectedProfileId=p?.id;
    if(p)requestAnimationFrame(()=>{
      const item=menu.children[i];
      if(!item?.isConnected)return;
      if(item.offsetTop<menu.scrollTop)menu.scrollTop=item.offsetTop;
      else if(item.offsetTop+item.offsetHeight>menu.scrollTop+menu.clientHeight)menu.scrollTop=item.offsetTop+item.offsetHeight-menu.clientHeight;
    });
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
        if(key==="title"||key==="id")menu.children[i].firstElementChild.textContent=p.title||p.id||t("New profile","Новый профиль");
        if(key==="id"&&state.setup_complete)selectedProfileId=p.id;
      };
      const basic=key==="title"||key==="keywords";
      field.required=basic;
      field.setAttribute("aria-label",label);
      field.setAttribute("aria-describedby","hint-"+key);
      const hint=el("span","hint",p.rules?.length&&key==="keywords"?t("Used for discovery. Catalog matching uses the rules below.","Эти фразы используются для поиска. Для отбора действуют правила ниже."):hints[key]);hint.id="hint-"+key;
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
    if(state.setup_complete){editor.append(stats);drawSearches()}
    editor.append(inputs);
    if(p.rules?.length){
      const rules=el("details","box",el("summary","",t("Matching rules","Правила отбора")+" · "+p.rules.length),
        el("p","hint",t("First matching rule wins. Each line requires one term in metadata or a current README. Edit rules through JSON import.","Срабатывает первое подходящее правило. В каждой строке нужен хотя бы один признак. Проверяются карточка и актуальный README. Правила можно изменить через импорт JSON.")));
      for(const rule of p.rules)rules.append(el("strong","",rule.label,rule.adapt?t(" · For adaptation"," · Для адаптации"):""),
        ...rule.all.map(group=>el("p","hint",group.join(" · "))),
        rule.none?.length?el("p","hint",t("Exclude · ","Исключить · ")+rule.none.join(" · ")):"");
      editor.append(rules);
    }
    editor.append(advanced,button(t("Remove profile","Убрать профиль"),()=>{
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
    if(drafts.working()){show(t("Wait for the request to finish.","Дождитесь завершения запроса."),true);return false}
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
  edit(Math.max(0,profiles.findIndex(p=>p.id===selectedProfileId)));
  const drafts=draftProfile(prefs,append);
  const view=el("div","profile-form",
      el("p","hint",t("To create a profile manually, enter a name and keywords. All other settings are optional.","Для ручного создания достаточно названия и ключевых слов. Остальные настройки можно оставить как есть.")),
      el("div","row box",add,reserved.length?null:profileTransfer(profiles,edit,validate)),
      reserved.length?null:el("p","hint share",t("JSON includes profile names and search terms. Review them before sharing.","В JSON попадут названия профилей и поисковые фразы. Проверьте их перед публикацией.")),
      drafts.view,
      el("div","grid edit box",el("div","",menu),editor));
  return {view,validate,drawSearches,setDraft:drafts.setDraft,disconnect:drafts.disconnect};
}

function settings(){
  const profiles=structuredClone(state.profiles);
  const enabled=new Set(state.sources);
  const choices=sourceOptions(enabled,true);
  const prefs={...state.preferences};
  const controls=scanControls(prefs);
  const form=profileEditor(profiles,prefs,[],enabled);
  choices.onchange=form.drawSearches;
  const ai=aiConnections(form.setDraft);
  const validate=form.validate;
  const save=button(t("Save settings","Сохранить настройки"),()=>{
    if(!ai.ready()||!canSave(enabled,prefs)||!validate())return;
    change("settings",{profiles,sources:[...enabled],preferences:prefs},t("Settings saved","Настройки сохранены"),save);
  },"primary");
  const reset=button(t("Restore TOML defaults","Вернуть настройки из TOML"),()=>{
    if(ai.ready()&&confirm(t("Restore TOML defaults? AI connections and task choices are kept.","Вернуть настройки из TOML? ИИ-подключения и выбор моделей сохранятся.")))change("settings",{reset:true},t("Restored TOML defaults","Восстановлены настройки TOML"),reset);
  });
  main.append(title(tabs.settings,badge(state.overridden?t("Saved settings","Настройки из базы"):t("TOML defaults","Настройки из TOML"),"info")),
    panel(t("Scanning and integrations","Сканирование и интеграции"),el("div","grid box",controls.mode,controls.integrations)),
    panel(aiLabel,ai.view),
    panel(t("Sources","Источники"),el("p","hint",t("Select sources to scan. Each source shows the status, time and result count of its latest scan.","Отмеченные источники участвуют в сканировании. Указаны статус, время и число результатов последней проверки.")),choices,sourceDiagnostics()),
    panel(t("Profiles","Профили"),form.view),
    el("div","row panel actions",reset,save));
  main.oninput=()=>{dirty=true};
  if(state.runs.length)main.append(panel(t("Recent scans","Последние сканирования"),el("div","history",table([t("Started","Начало"),t("Finished","Завершение"),t("Status","Статус"),t("Projects","Проектов")],state.runs.map(run=>el("tr","",el("td","",date(run.started_at)),el("td","",date(run.finished_at)),el("td","",status(run.status)),el("td","",num(run.processed))))))));
}
let queueTimer,refreshQueue;
function queueTime(seconds){
  if(!Number.isFinite(seconds)||seconds<0)return "—";
  if(seconds<60)return "< 1 "+t("min","мин");
  const mins=Math.ceil(seconds/60), hours=Math.floor(mins/60);
  const part=(n,unit)=>n?num(n)+" "+unit:"";
  return [part(Math.floor(hours/24),t("d","дн")),part(hours%24,t("h","ч")),
    hours<24?part(mins%60,t("min","мин")):""].filter(Boolean).join(" ");
}
function queueView(rev){
  let data,request=0,sending=false,stale=false,failedOnly=false,offset=0,rowsKey,profilesKey;
  const limit=10;
  const statusBox=el("div","flex",badge(t("Loading…","Загрузка…")));
  statusBox.setAttribute("role","status");
  const warning=el("div","bad gap");
  warning.setAttribute("role","alert");
  warning.hidden=true;
  const summaryBox=el("div"), current=el("div"), jobs=el("div");
  const pause=button("",()=>send({action:data.paused?"resume":"pause"}),"primary");
  const retry=button(t("Retry all failed","Повторить все с ошибками"),()=>send({action:"retry"}));
  const profile=select([],"");
  const boost=button(t("Move to front","В начало очереди"),()=>send({action:"profile",profile_id:profile.value}));
  const target=/^#queue\/(\d+)$/.exec(location.hash)?.[1];
  const query=input("search",target?"#"+target:"");
  query.placeholder=t("Search by name or #ID","Поиск по названию или #ID");
  query.setAttribute("aria-label",query.placeholder);
  const waiting=button("",()=>choose(false)), failures=button("",()=>choose(true));
  const prev=button("←",()=>{offset-=limit;drawJobs()},"",t("Previous page","Назад"));
  const next=button("→",()=>{offset+=limit;drawJobs()},"",t("Next page","Далее"));
  const range=el("span","hint");
  const pages=el("div","row box",range,el("div","flex",prev,next));
  const controls=el("div","box",
    el("div","row gap",el("h2","",t("Review order","Порядок проверки")),retry),
    el("div","flex queue-profile",el("label","",t("Profile priority · projects waiting","Приоритет профиля · проектов в ожидании"),profile),boost),
    el("div","row box gap",el("div","flex",waiting,failures),el("div","search",icon("search"),query)),jobs,pages);
  const area=el("div","queue",summaryBox,el("section","panel pad",current,controls));
  area.hidden=pause.hidden=true;
  main.append(title(tabs.queue,el("div","flex",statusBox,pause)),warning,area);
  const locked=()=>!data?.online||stale||sending||data.commands>0;
  function updateButtons(){
    pause.disabled=locked();
    retry.disabled=locked()||!data.failed;
    boost.disabled=locked()||!profile.value;
    for(const b of jobs.querySelectorAll("button"))b.disabled=locked();
  }
  profile.onchange=updateButtons;
  query.oninput=()=>{offset=0;drawJobs()};
  function choose(failed){
    failedOnly=failed;
    offset=0;
    drawJobs();
  }
  function drawJobs(){
    const all=failedOnly?data.failures:data.waiting;
    const term=query.value.trim().toLowerCase();
    const byNumber=/^#\d+$/.test(term);
    const matches=all.map((p,i)=>({p,i})).filter(({p})=>byNumber?"#"+p.id===term:p.name.toLowerCase().includes(term));
    offset=Math.max(0,Math.min(offset,Math.floor((matches.length-1)/limit)*limit));
    const visible=matches.slice(offset,offset+limit);
    waiting.textContent=t("Waiting","Ожидают")+" · "+num(data.waiting.length);
    failures.textContent=t("Failed","Ошибки")+" · "+num(data.failed);
    for(const tab of [waiting,failures]){
      const active=(tab===failures)===failedOnly;
      tab.classList.toggle("active",active);
      tab.setAttribute("aria-pressed",String(active));
    }
    pages.hidden=matches.length<=limit;
    range.textContent=num(offset+1)+"–"+num(offset+visible.length)+" / "+num(matches.length);
    prev.disabled=!offset;
    next.disabled=offset+limit>=matches.length;
    const key=JSON.stringify([failedOnly,visible,term,data.current?.id]);
    if(rowsKey===key)return;
    rowsKey=key;
    jobs.replaceChildren();
    if(!visible.length){
      const message=data.current&&term==="#"+data.current.id?t("Already in progress","Уже проверяется"):
        term?t("No matches in this list","В этом списке совпадений нет"):
        failedOnly?t("No failures","Нет ошибок"):t("No projects waiting","Нет ожидающих проектов");
      jobs.append(el("p","muted",message));
    }
    for(const {p,i} of visible){
      const move=t("Review next","Проверить следующим");
      const action=failedOnly?null:i===0?badge(t("Next","Следующий"),"good"):
        button(move,()=>send({action:"prioritize",project_id:p.id}),"",move+" · "+p.name);
      jobs.append(el("div","queue-job",el("span","muted",num(i+1)),el("div","",projectLink(p),reviewNote(p),
        p.attempts?el("div","hint",t("Attempts · ","Попыток · ")+num(p.attempts)):null),action));
    }
    updateButtons();
  }
  function draw(){
    const d=data, running=d.online&&!d.paused;
    area.hidden=pause.hidden=false;
    warning.hidden=!stale;
    pause.textContent=d.paused?t("Resume","Продолжить"):d.current?t("Pause after this project","Пауза после текущего проекта"):t("Pause","Пауза");
    statusBox.replaceChildren(!d.online?badge(t("Worker offline","Обработчик недоступен"),"bad"):
      d.paused?badge(d.current?t("Pausing after this project","Завершает проект перед паузой"):t("Paused","На паузе"),"warn"):
      d.current?badge(t("Reviewing","Идёт проверка"),"good"):
      d.pending&&d.last_error?.includes("Ollama / chat")&&d.last_error.includes("transport")?
        badge(t("Ollama connection error","Ошибка связи с Ollama"),"bad"):
      badge(d.pending?t("Waiting to start","Ожидание запуска"):t("Waiting for new projects","Ожидание новых проектов"),"info"));
    if(d.online&&(sending||d.commands))statusBox.append(badge(t("Applying…","Применяем…")));
    const stat=(label,value)=>el("div","stat",el("div","meta",label),el("strong","",value));
    const progress=el("progress");
    progress.setAttribute("aria-label",t("Reviewed","Проверено"));
    progress.max=d.total||1;
    progress.value=d.done;
    summaryBox.replaceChildren(el("section","stats",
      stat(t("Reviewed","Проверено"),num(d.done)+" / "+num(d.total)),
      stat(t("Remaining incl. current","Осталось с текущим"),num(d.pending)),
      stat(t("Projects per hour","Проектов в час"),num(d.rate_per_hour==null?null:Math.round(d.rate_per_hour*10)/10)),
      stat(t("Estimated time left","Примерно осталось"),running&&d.pending?queueTime(d.eta_seconds):"—"),progress));
    current.replaceChildren(el("div","row",el("h2","","Ollama · "+(d.model||"—")),
      el("span","hint",t("Updated · ","Обновлено · ")+date(d.updated))));
    current.append(el("p","hint",t("Reviewed includes projects with insufficient evidence. Open a project to see the status of each analysis.","В число проверенных входят проекты с недостаточными данными. Статус каждого разбора указан в карточке.")));
    if(d.reviews)current.append(el("p","hint",t("Rechecks included in remaining jobs · ","Повторных проверок среди оставшихся · ")+num(d.reviews)));
    if(d.embedding)current.append(el("p","hint",t("Embeddings · ","Векторная модель · ")+d.embedding));
    if(d.current)current.append(el("div","flex queue-now",icon("clock"),d.online?t("Reviewing","На проверке"):t("Last active","Последний проект"),
      projectLink(d.current),reviewNote(d.current),el("span","hint",t("Started · ","Начало · ")+date(d.current.started))));
    if(!d.online)current.append(el("div","box",el("p","",t("Check the worker. If stopped, start it in the project directory.","Проверьте обработчик. Если он остановлен, запустите из папки проекта.")),
      el("p","",el("code","","docker compose up -d --build ollama-batch")),
      el("p","hint",t("Without Docker · ","Без Docker · "),el("code","","./forgeglimpse ollama-batch catalog --follow")),
      el("p","hint","Windows · ",el("code","",".\\forgeglimpse.exe ollama-batch catalog --follow"))));
    if(d.last_error){
      const hint=t("Check the worker log, Ollama and the installed models.","Проверьте журнал обработчика, доступность Ollama и установленные модели.");
      current.append(el("p","bad box",t("Last error · ","Последняя ошибка · ")+d.last_error+". "+hint));
    }
    const key=JSON.stringify(d.profiles);
    if(key!==profilesKey){
      const selected=profile.value;
      profile.replaceChildren(new Option(t("Select a profile","Выберите профиль"),""));
      for(const p of d.profiles)if(p.count)profile.add(new Option(p.title+" · "+num(p.count),p.id));
      profile.value=selected;
      if(profile.selectedIndex<0)profile.selectedIndex=0;
      profilesKey=key;
    }
    drawJobs();
    updateButtons();
  }
  async function send(body){
    if(locked())return;
    sending=true;
    request++;
    clearTimeout(queueTimer);
    draw();
    try{
      const result=await api("queue",body);
      if(!result.ok)throw Error(t("Command rejected","Команда отклонена"));
      if(rev===revision)show(t("Command accepted","Команда принята")+(["pause","resume"].includes(body.action)?"":t(" · Projects — "," · Проектов — ")+num(result.count)));
    }catch(e){
      if(rev===revision)show(t("Could not change the queue. ","Не удалось изменить очередь. ")+e.message,true);
    }finally{
      if(rev===revision){sending=false;stale=true;poll()}
    }
  }
  async function poll(){
    if(sending||rev!==revision)return;
    clearTimeout(queueTimer);
    const id=++request;
    try{
      const result=await api("queue");
      if(rev!==revision||id!==request)return;
      if(!data&&target&&result.failures.some(p=>String(p.id)===target))failedOnly=true;
      data=result;
      stale=false;
      draw();
    }catch(e){
      if(rev!==revision||id!==request)return;
      stale=true;
      warning.hidden=false;
      warning.textContent=t("Could not refresh. Retrying in 5 s. ","Не удалось обновить. Повтор через 5 с. ")+e.message;
      statusBox.replaceChildren(badge(t("No connection","Нет связи"),"bad"));
      updateButtons();
    }finally{
      if(rev===revision&&id===request)queueTimer=setTimeout(poll,5000);
    }
  }
  refreshQueue=poll;
  poll();
}
async function render(){
  if(!state)return;
  clearTimeout(queueTimer);
  refreshQueue=null;
  clearTimeout(catalogTimer);
  catalogRequest?.abort();
  clearTimeout(firstScanTimer);
  clearTimeout(searchTimer);
  const rev=++revision;
  main.replaceChildren();
  main.oninput=null;
  const tab=route();
  document.title=(Object.hasOwn(tabs,tab)?tabs[tab]:t("Project","Проект"))+" · ForgeGlimpse";
  nav.hidden=refreshButton.hidden=!state.setup_complete;
  if(!state.setup_complete){wizard();return}
  updateNav();
  try{
    if(/^#(?:project|architecture)\/\d+$/.test(location.hash)){
      await detail(Number(location.hash.split("/")[1]),rev);return;
    }
    previousTab=Object.hasOwn(tabs,tab)?tab:"projects";
    switch(tab){
      case "radar":await radarView(rev);break;
      case "watch":list(true);break;
      case "recommend":await recommendView(rev);break;
      case "growth":await growthView(rev);break;
      case "clusters":await clusters(rev);break;
      case "queue":queueView(rev);break;
      case "compare":compare();break;
      case "settings":settings();break;
      default:list(false);
    }
  }catch(e){if(rev===revision)failure(e)}
}
let dirty=false,unsavedModels=false;
window.addEventListener("beforeunload",e=>{if(dirty||unsavedModels){e.preventDefault();e.returnValue=true}});
refreshButton.onclick=()=>{
  if(refreshQueue)return refreshQueue();
  if((!dirty&&!unsavedModels)||confirm(t("Discard unsaved changes?","Отменить несохранённые изменения?"))){dirty=unsavedModels=false;reload()}
};
window.addEventListener("hashchange",event=>{
  if((dirty||unsavedModels)&&!confirm(t("Discard unsaved changes?","Отменить несохранённые изменения?"))){
    history.replaceState(null,"","#settings");return;
  }
  dirty=unsavedModels=false;
  const returned=new URL(event.oldURL).hash.startsWith("#project/")&&route()===previousTab;
  if(!returned&&route()!=="project"){
    if(location.hash.startsWith("#projects/")||location.hash==="#projects")filters.projects=null;
    page=0;
  }
  window.scrollTo(0,0);render();
});
document.querySelector(".skip").onclick=e=>{e.preventDefault();main.focus()};
reload();
