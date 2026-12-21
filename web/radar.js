// Alternatives, their evidence and the local decision journal.
async function radarView(rev) {
  const defaults={days:"7",kind:"",feature:"",decision:"",event:"",q:"",page:0};
  const f=filters.radar??={...defaults};
  const kinds=new Map([["direct",t("Direct alternative","Прямой аналог")],["component",t("Component","Компонент")],
    ["inactive",t("No longer matches","Больше не совпадает")]]);
  const decisions=new Map([["use",t("Use","Использовать")],["adapt",t("Adapt","Адаптировать")],
    ["watch",t("Observe","Наблюдать")],["reject",t("Reject","Отклонить")]]);
  const events=new Map([["new",t("New matches","Новые совпадения")],["changed",t("Changed","С изменениями")],
    ["important",t("Beyond activity","Кроме счётчиков активности")],["release",t("Release","Релиз")],["license",t("License","Лицензия")],["archived",t("Archived","Архивирован")],
    ["resumed",t("Unarchived","Возобновлён")],["activity",t("Activity","Активность")],["readme","README"],
    ["features",t("Features","Функции")],["sources",t("Sources mentioned","Упоминания источников")]]);
  // Each entry gives a baseline, a falsifiable test and the likely work to adopt it.
  // Nothing here scores a candidate as verified on the strength of a README.
  const tests=new Map([
    ["discovery",[t("Discovery","Поиск проектов"),t("Keyword profiles and general scans","Профили по ключевым словам и общий поиск"),
      t("Compare useful new finds on two identical profiles over a week.","За неделю сравнить число полезных находок по двум одинаковым профилям."),t("New query rules","Новые правила поиска")]],
    ["tracking",[t("Monitoring","Мониторинг"),t("Watchlist and snapshots","Наблюдение и снимки"),
      t("Time detection of the same ten releases.","Сравнить задержки обнаружения одних и тех же десяти релизов."),t("Scheduler and history","Планировщик и история")]],
    ["growth",[t("Growth","Рост"),t("Star growth and GitHub activity","Рост звёзд и активность GitHub"),
      t("Compare 7-day rankings against actual star and PR counts for 20 projects.","Сверить недельные рейтинги с фактическими звёздами и PR на 20 проектах."),t("Historical data and ranking","Исторические данные и рейтинг")]],
    ["semantic",[t("Semantic search","Поиск по смыслу"),t("Text search and profile synonyms","Текстовый поиск и синонимы профиля"),
      t("Check recall on 10 paraphrased queries at the same precision.","Сравнить полноту на 10 перефразированных запросах при одинаковой точности."),t("New index and model","Новый индекс и модель")]],
    ["recommendations",[t("Recommendations","Рекомендации"),t("Ten daily picks with ratings","Десять рекомендаций в день с оценками"),
      t("Rate two top tens blindly and compare useful shares.","Оценить вслепую две десятки и сравнить долю полезных."),t("Ranking and feedback","Ранжирование и обратная связь")]],
    ["alerts",[t("Alerts","Уведомления"),t("Telegram digests","Сводки Telegram"),
      t("Count missed and duplicate alerts on ten releases.","Подсчитать пропуски и дубли уведомлений по десяти релизам."),t("Delivery and retries","Доставка и повторы")]],
    ["local",[t("Local deployment","Локальный запуск"),t("Binary and PostgreSQL or Docker Compose","Приложение с PostgreSQL или Docker Compose"),
      t("Measure setup time and idle RAM on a clean installation.","Замерить время установки и память в простое на чистой системе."),t("Packaging and upgrades","Сборка и обновление")]],
    ["privacy",[t("Privacy","Приватность"),t("Local storage and optional cloud models","Локальное хранение и облачные модели по выбору"),
      t("Compare outgoing traffic on the same synthetic profile.","Сравнить исходящий трафик на одном тестовом профиле."),t("Data flow review","Проверка передачи данных")]],
    ["analysis",[t("Project analysis","Анализ проектов"),t("Scoring and optional local AI","Оценка по правилам и локальная модель по выбору"),
      t("Verify ten reports against source files and count errors.","Проверить десять отчётов по исходным файлам и подсчитать ошибки."),t("Evidence and validation","Сбор подтверждений и проверка")]],
    ["api",[t("API","API"),t("Local HTTP API","Локальный HTTP API"),
      t("Compare the requests needed to export 100 records.","Сравнить число запросов для выгрузки 100 карточек."),t("API adapter","Адаптер API")]],
    ["integrations",[t("Integrations","Интеграции"),t("Telegram and JSON profiles","Telegram и профили JSON"),
      t("Replay a failed delivery and check for duplicates.","Повторить доставку после сбоя и проверить дубли."),t("Connector and retry logic","Подключение и обработка сбоев")]],
    ["multi_source",[t("Source coverage","Охват источников"),t("Public hosts, registries and feeds","Хостинги, реестры пакетов и ленты"),
      t("Check unique projects per source with equal API quotas.","Сравнить уникальные проекты по источникам при равных квотах API."),t("Collector and deduplication","Сборщик и устранение дублей")]],
    ["license",[t("License","Лицензия"),"AGPL-3.0-only",
      t("Check LICENSE at the revision under review.","Проверить LICENSE в выбранной ревизии."),t("Compatibility review","Проверка совместимости")]]
  ]);
  const projectScope=t("Whole project","Весь проект");
  const label=k=>k?(tests.get(k)?.[0]||k):projectScope;
  const unknown=t("Unknown","Неизвестно"),loading=t("Loading…","Загрузка…");
  const board=el("div","radar"),weekly=el("section","panel pad"),catalog=el("section","radar-catalog");
  const statusLine=el("p","hint");statusLine.setAttribute("role","status");
  board.append(title(tabs.radar),weekly,radarSources(),statusLine,catalog);
  main.append(board);

  function proof(p,v) {
    const source=link(v.url||p.url,v.path||t("Source","Источник"));
    const block=el("div","radar-proof",source," · ",v.excerpt);
    if(v.doc_id) {
      const doc=el("div","hint");
      const open=button(t("Read saved text","Сохранённый текст"),async()=>{
        open.disabled=true;doc.textContent=loading;
        try {
          const data=await api("project/"+p.id+"/documents/"+v.doc_id);
          doc.replaceChildren(el("pre","document-body",data.body));
          open.remove();
        }catch(e){doc.textContent=e.message;open.disabled=false}
      });
      block.append(" ",open,doc);
    }
    return block;
  }
  function experiment(p,key,v) {
    const [,base,trial,work]=tests.get(key)||[];
    const effort=["semantic","analysis","multi_source"].includes(key)?t("high","высокая"):
      ["discovery","license"].includes(key)?t("low for a first check","низкая для первой проверки"):t("medium","средняя");
    return el("div","radar-experiment",proof(p,v),
      el("p","hint",t("Source claim only. No comparative test here establishes an advantage.",
        "Сведения из источника. Для вывода о преимуществе нужен сравнительный замер.")),
      el("p","",el("b","","ForgeGlimpse · "),base||unknown),
      el("p","",el("b","",t("First experiment · ","Первый эксперимент · ")),trial||unknown),
      el("p","hint",t("Estimated effort · ","Ориентировочная трудоёмкость · "),effort,". ",work||unknown,
        t(". Budget unknown until prototyping and license review.",". Бюджет неизвестен до прототипа и проверки лицензии.")));
  }
  function links(p) {
    return el("div","flex",link("#project/"+p.id,t("Project card","Карточка проекта")),
      link("#architecture/"+p.id,t("Architecture","Архитектура")),link(p.url,t("Original","Оригинал")));
  }
  function editor(p,key) {
    const current=p.decisions||{[key]:p.decision};
    const keys=key?[key]:unique([...Object.keys(p.features),...Object.keys(current)]);
    const scope=select(key?[[key,label(key)]]:[["",projectScope],...keys.map(k=>[k,label(k)])],key||"");
    const choice=select([["",t("Choose","Выбрать")],...decisions],current[scope.value]||"");
    const why=el("textarea");why.required=true;why.maxLength=500;why.rows=2;
    scope.onchange=()=>{choice.value=current[scope.value]||""};
    const message=el("span","hint");message.setAttribute("role","status");
    const save=button(t("Save decision","Сохранить решение"),async()=>{
      if(!choice.value||!why.value.trim()){
        message.textContent=t("Select a decision and give a reason.","Выберите решение и укажите причину.");return;
      }
      save.disabled=true;message.textContent=t("Saving…","Сохраняю…");
      try {
        await api("radar/decision",{project_id:p.id,feature:scope.value,decision:choice.value,reason:why.value.trim()});
        if(revision!==rev)return;
        show(t("Decision saved locally","Решение сохранено локально"));
        await refresh();
      }catch(e){message.textContent=e.message}
      finally{save.disabled=false}
    },"primary");
    return el("div","radar-editor",
      el("label","",t("Scope","Область"),scope),el("label","",t("Decision","Решение"),choice),
      el("label","",t("Reason","Причина"),why),el("div","",save,message),
      el("p","hint",t("Local record only. Watchlist and code stay unchanged.","Личная запись. Список наблюдения и код остаются без изменений.")));
  }
  function weeklyPicks(data) {
    function week(event){
      Object.assign(f,defaults,{event});
      refresh(true);
    }
    weekly.replaceChildren(el("h2","",t("Ideas to test this week","Что проверить на этой неделе")),
      el("p","hint",t("Up to five features from the last seven days. We prioritize your decisions, saved documents, recent changes, direct matches and project scores.",
        "До пяти функций за последние семь дней. В приоритете ваши решения, сохранённые документы, свежие изменения, прямые аналоги и оценка проекта.")));
    weekly.append(el("div","flex radar-week",
      button(t("New matches · ","Новых за неделю · ")+num(data.new_week),()=>week("new")),
      button(t("Important changes · ","Значимые изменения · ")+num(data.important_week),()=>week("important"),"",
        t("Projects with changes beyond activity counters","Проекты с изменениями помимо счётчиков активности"))));
    if(data.pending_index)weekly.append(el("p","hint",t("Indexing in progress. Projects pending · ","Идёт проверка каталога. Осталось проектов · ")+num(data.pending_index)));
    if(!data.weekly.length)weekly.append(el("p","",t("No candidates yet.","Пока нет кандидатов.")));
    for(const p of data.weekly){
      weekly.append(el("details","radar-pick",
        el("summary","",label(p.feature)," · ",p.name,p.decision?" · "+decisions.get(p.decision):null),
        experiment(p,p.feature,p.proof),links(p),editor(p,p.feature)));
    }
  }

  function eventValue(kind,v){
    if(v==null)return unknown;
    if(kind==="activity")return [
      v.stars!=null?"★ "+num(v.stars):null,
      v.pushed_at?date(v.pushed_at):null,
      v.activity_commits_7d!=null?num(v.activity_commits_7d)+t(" commits / week"," коммитов за неделю"):null,
      v.activity_prs_7d!=null?num(v.activity_prs_7d)+t(" PRs / week"," PR за неделю"):null
    ].filter(Boolean).join(" · ")||unknown;
    if(Array.isArray(v))return v.map(x=>kind==="features"?label(x):srcName(x)).join(", ")||"—";
    if(kind==="found")return kinds.get(v)||unknown;
    if(kind==="readme")return String(v).slice(0,12);
    return typeof v==="object"?JSON.stringify(v):String(v);
  }
  function journal(p,days) {
    const log=el("div","radar-log");
    const part=el("details","",el("summary","",t("Changes over ","Изменения за ")+days+
      t(" days and decision history"," дней и история решений")),log);
    let loaded=false;
    part.ontoggle=async()=>{
      if(!part.open||loaded)return;
      loaded=true;log.textContent=loading;
      try {
        const data=await api("radar/"+p.id+"/history?days="+days);
        log.replaceChildren(el("h3","",t("Observed changes","Зафиксированные изменения")));
        if(Date.parse(p.first_seen)>Date.now()-days*86400000)log.append(el("p","hint",
          t("Monitoring started during this period. Earlier history may be incomplete.","Мониторинг начался в этом периоде. История до его начала может быть неполной.")));
        if(!data.events.length)log.append(el("p","hint",t("No recorded events for this period.","За этот период нет записей.")));
        for(const e of data.events){
          const name=e.kind==="found"?t("First match","Первое совпадение"):events.get(e.kind)||e.kind;
          const change=["archived","resumed"].includes(e.kind)?null:
            el("span","",e.old!=null?eventValue(e.kind,e.old)+" → ":null,eventValue(e.kind,e.new));
          log.append(el("div","flex",el("span","hint",date(e.at)),link(e.url||p.url,name),change));
        }
        log.append(el("h3","",t("Decisions · all time","Решения за всё время")));
        if(!data.decisions.length)log.append(el("p","hint",t("No decisions yet.","Решений пока нет.")));
        for(const d of data.decisions)log.append(el("div","",el("span","hint",date(d.at)),
          " · ",label(d.feature)," · ",el("strong","",decisions.get(d.decision))," · ",d.reason));
      }catch(e){
        loaded=false;
        log.replaceChildren(el("p","bad",e.message),button(t("Retry","Повторить"),()=>part.ontoggle()));
      }
    };
    return part;
  }
  function card(p,days) {
    const details=el("details","",el("summary","",t("Compare features with ForgeGlimpse","Сравнить функции с ForgeGlimpse")));
    const missing=[];
    for(const [k] of tests){
      const v=p.features[k];
      if(!v){missing.push(label(k));continue}
      details.append(el("h3","",label(k)),experiment(p,k,v));
    }
    if(missing.length)details.append(el("p","hint",t("Insufficient evidence · ","Не хватает данных · ")+missing.join(", ")));
    const measurement=el("details","",el("summary","",t("Compare measurements","Сравнить замеры")));
    measurement.ontoggle=()=>{
      if(!measurement.open)return;
      measurement.append(radarComparison(p,days));
      measurement.ontoggle=null;
    };
    const badges=el("div","flex",badge(kinds.get(p.kind),p.kind==="direct"?"good":""),
      !p.active?badge(kinds.get("inactive"),"warn"):null,
      p.archived?badge(events.get("archived"),"warn"):null,
      p.fresh?badge(t("New match","Новое совпадение"),"info"):null,
      ...Object.entries(p.decisions).map(([k,d])=>badge(label(k)+" · "+decisions.get(d),d==="reject"?"warn":"good")));
    const changes=(p.changes||[]).map(k=>events.get(k)||k).join(", ");
    const dateOrUnknown=s=>date(s)==="—"?unknown:date(s);
    const info=el("div","radar-meta",
      el("span","",t("Created · ","Создан · ")+dateOrUnknown(p.created_at)),
      el("span","",t("In catalog since · ","В каталоге с · ")+date(p.catalog_at)),
      el("span","",t("Matched · ","Найден как аналог · ")+date(p.first_seen)),
      el("span","",t("Checked · ","Проверен · ")+date(p.checked_at)));
    const primary=p.reasons?.[0];
    return el("article","panel pad radar-card",
      el("div","row",el("h2","",link("#project/"+p.id,p.name)),
        el("div","flex",badge("★ "+num(p.stars)),badge(p.license||t("License unknown","Лицензия неизвестна")),watch(p))),
      badges,info,
      p.parent_url?link(p.parent_url,t("Fork of ","Форк ")+p.parent_url):null,
      primary?el("div","",el("strong","",label(primary.key)),proof(p,primary)):null,
      p.sources?.length?el("p","hint",t("Sources mentioned · ","Упомянуты источники · ")+p.sources.map(srcName).join(", ")):null,
      changes?el("p","",el("b","",date(p.last_change)+" · "),changes):null,
      links(p),el("div","radar-actions",details,measurement,journal(p,days),
        el("details","",el("summary","",t("Record a decision","Записать решение")),editor(p))));
  }
  function controls(data) {
    function field(k,title,options){
      const s=select(options,f[k]);
      s.onchange=()=>{f[k]=s.value;f.page=0;refresh()};
      return el("label","",title,s);
    }
    const q=input("search",f.q);q.maxLength=200;
    q.placeholder=t("Name, URL or excerpt","Название, адрес или фрагмент");
    const apply=button(t("Find","Найти"));apply.type="submit";
    const form=el("form","panel pad radar-filters",
      el("div","row",el("h2","",t("All matches","Все совпадения")+" · "+num(data.count)),
        el("div","flex",button(t("New · ","Новых · ")+num(data.fresh),()=>quick("new")),
          button(t("Changed · ","Изменились · ")+num(data.changed),()=>quick("changed")))),
      el("div","radar-fields",
        field("days",t("Period","Период"),[["7",t("7 days","7 дней")],["30",t("30 days","30 дней")]]),
        field("kind",t("Type","Тип"),[["",t("All types","Все типы")],...kinds]),
        field("feature",t("Feature","Функция"),[["",t("Any feature","Любая функция")],...Array.from(tests.keys(),k=>[k,label(k)])]),
        field("event",t("Event","Событие"),[["",t("Any event","Любое событие")],...events]),
        field("decision",t("Decision","Решение"),[["",t("Any decision","Любое решение")],["pending",t("Undecided","Без решения")],...decisions])),
      el("div","flex radar-query",el("label","",t("Search matches","Поиск по совпадениям"),q),apply,
        button(t("Reset","Сбросить"),()=>quick(""))));
    function quick(event){
      Object.assign(f,defaults,{days:f.days,event});
      refresh();
    }
    form.onsubmit=e=>{e.preventDefault();f.q=q.value.trim();f.page=0;refresh()};
    return form;
  }
  function pages(data){
    const count=Math.max(1,Math.ceil(data.total/data.size));
    const go=n=>{f.page=n;refresh(true)};
    const next=button(t("Next","Далее"),()=>go(f.page+1));
    const prev=button(t("Previous","Назад"),()=>go(f.page-1));
    next.disabled=f.page+1>=count;prev.disabled=f.page<=0;
    return el("div","row gap",el("strong","",t("Matches · ","Найдено · ")+num(data.total)),
      count>1?el("div","flex",prev,num(f.page+1)+" / "+num(count),next):null);
  }
  let request=0;
  async function refresh(scroll=false) {
    const token=++request;
    statusLine.textContent=loading;
    catalog.setAttribute("aria-busy","true");
    try{
      const data=await api("radar?"+new URLSearchParams(f));
      if(revision!==rev||token!==request)return;
      if(f.page&&f.page*data.size>=data.total){
        f.page=Math.max(0,Math.ceil(data.total/data.size)-1);return refresh(scroll);
      }
      weeklyPicks(data);
      catalog.replaceChildren(controls(data),pages(data),...data.projects.map(p=>card(p,data.days)));
      if(!data.total)catalog.append(el("div","empty",data.count?
        t("No matches for these filters.","По этим фильтрам ничего не найдено."):
        t("No matches indexed yet. Check the source status and refresh after the next scan.",
          "Совпадений в индексе пока нет. Проверьте источники и обновите страницу после обхода.")));
      if(data.total>data.size)catalog.append(pages(data));
      statusLine.replaceChildren();
      if(scroll)catalog.scrollIntoView({block:"start"});
    }catch(e){
      if(revision===rev&&token===request)statusLine.replaceChildren(el("span","bad",e.message)," ",
        button(t("Retry","Повторить"),()=>refresh()));
    }finally{
      if(token===request)catalog.removeAttribute("aria-busy");
    }
  }
  await refresh();
}
