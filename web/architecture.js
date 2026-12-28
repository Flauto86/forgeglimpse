// Static review uses only the local archive. Opening this panel never starts a download.
function architecturePanel(p,rev) {
  const content=el("div","arch-body");
  const panel=el("details","panel pad architecture",
    el("summary","",t("Architecture analysis","Разбор архитектуры")),content);
  const endpoint="architecture/"+p.id;
  let loaded=false;
  const layers={
    entry:t("Entry points","Точки входа"),ui:t("Interface","Интерфейс"),
    api:t("API and routes","API и маршруты"),domain:t("Business logic","Бизнес-логика"),
    jobs:t("Workers and queues","Фоновые задачи и очереди"),storage:t("Storage","Хранение данных"),
    integration:t("Integrations","Интеграции"),deploy:t("Deployment","Развёртывание"),
    checks:t("Tests and CI","Тесты и CI"),stack:t("Languages and tooling","Языки и инструменты"),
    mentions:t("Documentation mentions","Упоминания в документации")
  };
  const names={
    tests:t("Tests","Тесты"),main:t("Entry point","Точка входа"),declared:t("Launch declaration","Объявление запуска"),
    proxy:t("Reverse proxy","Обратный прокси"),manifest:t("Package manifest","Манифест пакета"),schema:t("Schema / migrations","Схема / миграции"),
    routes:t("Routes","Маршруты"),workers:t("Background tasks","Фоновые задачи"),
    services:t("Services / core","Сервисы / ядро"),models:t("Data models","Модели данных"),
    views:t("Views","Представления"),adapters:t("Adapters","Адаптеры"),search:t("Search index","Поисковый индекс")
  };
  const origins={
    path:t("Path hint","По пути"),metadata:t("Project metadata","Карточка"),dependency:t("Dependency record","Зависимость"),
    lock:t("Lockfile","Файл фиксации версий"),excerpt:t("Excerpt","Фрагмент"),config:t("Config","Конфигурация"),
    manifest:t("Manifest","Манифест"),code:t("Code","Код"),text:t("Text","Текст")
  };
  const verbs={
    module:t("Possible module link","Возможная связь модулей"),import:t("Import","Импорт"),
    depends_on:t("Startup dependency","Зависимость запуска"),read:t("SQL read","Чтение SQL"),write:t("SQL change","Изменение SQL")
  };
  function evidence(ref) {
    const caption=[origins[ref.source],ref.path+(ref.line?":"+ref.line:""),ref.revision?t("Tree ","Дерево ")+ref.revision.slice(0,12):null,ref.blob?t("Blob ","Blob ")+ref.blob.slice(0,12):null].filter(Boolean).join(" · ");
    if(!ref.doc)return el("span","hint",caption);
    const preview=el("div","hint");
    const item=el("details","arch-ref",el("summary","",caption),preview);
    let shown=false;
    item.ontoggle=async()=>{
      if(!item.open||shown)return;
      shown=true;
      preview.textContent=t("Loading saved lines…","Загрузка сохранённых строк…");
      try {
        const {body}=await api("project/"+p.id+"/documents/"+ref.doc);
        if(rev!==revision)return;
        const start=Math.max(0,ref.line-3);
        const lines=body.split(/\r?\n/).slice(start,ref.line+2);
        const block=el("pre","document-body");
        lines.forEach((value,i)=>{
          const n=i+start+1;
          block.append(el(n===ref.line?"mark":"span","",n+"  "+(value.length>600?value.slice(0,600)+"…":value)+"\n"));
        });
        preview.replaceChildren(block);
      } catch {
        shown=false;
        preview.textContent=t("Could not load. Reopen to retry.","Не удалось загрузить. Откройте повторно.");
      }
    };
    return item;
  }

  function adaptation(data) {
    const present=layer=>data.signals.some(s=>s.layer===layer);
    const checks=[];
    const coupled=data.edges.some(([, ,verb])=>["depends_on","read","write"].includes(verb));
    const dependencies=data.edges.filter(([, ,verb])=>verb==="depends_on");
    const clients=data.signals.filter(s=>s.layer==="integration" && s.name!=="adapters").map(s=>s.name);
    const persistence=data.signals.filter(s=>s.layer==="storage" && !["schema","models"].includes(s.name)).map(s=>names[s.name]||s.name);
    const entry=data.signals.find(s=>s.layer==="entry")?.proof.find(x=>x.path);
    const link=data.edges.find(([, ,verb])=>verb==="module");
    const verdict=!data.code?t("Need source files to judge reuse.","Для оценки переноса нужны исходники."):
      coupled?t("Check infrastructure dependencies before reuse.","Перед переносом проверьте инфраструктурные зависимости."):
      link?t("Start with a single module.","Начните с одного модуля."):
      t("Module boundaries still need verification.","Границы модулей требуют проверки.");
    if(link)checks.push(t("Trace inputs and outputs along ","Проследите входные и выходные данные по цепочке ")+link[0]+" → "+link[1]+".");
    else if(entry)checks.push(t("Check the launch path in ","Проверьте порядок запуска в ")+entry.path+".");
    else checks.push(t("Locate the startup command and sample inputs.","Найдите команду запуска и примеры входных данных."));
    if(present("storage"))checks.push((persistence.length?persistence.join(", ")+" · ":"")+t("Check the schema and test migrations on disposable data.","Сверьте схему и проверьте миграции на одноразовой базе."));
    if(dependencies.length)checks.push(t("Verify that these services are ready before startup · ","Проверьте готовность сервисов перед запуском · ")+unique(dependencies.map(([,to])=>to)).join(", "));
    if(present("jobs"))checks.push(t("Verify startup order, retries and duplicate handling.","Проверьте порядок запуска, повторы и защиту от дублей."));
    if(present("integration"))checks.push((clients.length?clients.join(", ")+" · ":"")+t("Replace external clients with test doubles and check quotas.","Подмените внешние клиенты в тестах и проверьте квоты."));
    checks.push(present("checks")?t("Check which tests cover the chosen path.","Проверьте, какие тесты покрывают выбранный сценарий."):t("Find or write a minimal test before porting.","До переноса найдите или напишите минимальный тест."));
    return el("section","box",el("h3","",t("Reuse assessment · hypothesis","Оценка адаптации · гипотеза")),
      el("strong","",verdict),bullets(checks),el("p","hint",t("License · ","Лицензия · "),p.data.license||"—"," · ",licenseHint(p.data.license)));
  }

  function render(data) {
    const statusLine=el("span","hint",t("Collection jobs pending · ","Заданий на сбор · ")+num(data.pending_jobs??data.pending));
    statusLine.setAttribute("role","status");
    const collect=button(t("Collect architecture files","Собрать файлы для разбора"),async()=>{
      collect.disabled=true;
      statusLine.textContent=t("Queueing…","Добавляем в очередь…");
      try {
        const result=await api(endpoint+"/collect",{});
        if(!result.ok||!result.queued)throw Error();
        statusLine.textContent=t("Queued. Refresh this analysis after collection.","В очереди. После сбора обновите разбор.");
      }catch(e) {
        statusLine.textContent=e.status===400?t("Collection requires a GitHub repository.","Сбор доступен для репозиториев GitHub."):
          t("Could not queue files. Try again.","Не удалось поставить в очередь. Повторите попытку.");
        collect.disabled=false;
      }
    });
    const controls=el("div","flex",data.github?collect:null,button(t("Refresh analysis","Обновить разбор"),load),statusLine);
    const summary=el("div","flex",badge(t("Verified selected files · ","Проверено выбранных файлов · ")+num(data.reviewed)+" / "+num(data.total),"info"),
      badge(t("Source · ","Исходники · ")+num(data.code)),badge(t("Manifests · ","Манифесты · ")+num(data.manifests)),
      badge(t("Known paths · ","Путей · ")+num(data.paths)),data.partial?badge(t("Excerpts · ","Фрагменты · ")+num(data.partial),"warn"):null);
    const coverage=el("div","flex",
      badge(t("Unavailable · ","Недоступно · ")+num(data.unavailable??0),"warn"),
      badge(t("Pending · ","Ожидают · ")+num(data.pending??0)),
      badge(t("Changed · ","Изменено · ")+num(data.changed??0),"warn"),
      badge(t("Unknown · ","Не подтверждено · ")+num(data.unknown??0)),
      badge(t("Not selected · ","Вне выборки · ")+num(data.excluded??0)),
      badge(t("Historical / outside selection · ","Исторические / вне выборки · ")+num(data.historical??0)),
      badge(t("Unverified archive · ","Непроверенный архив · ")+num(data.unverified_archive??0)));
    content.replaceChildren(summary,coverage,el("p","hint",data.revision?t("Saved tree snapshot: ","Снимок сохранённого дерева: ")+data.revision:t("No verified tree snapshot.","Нет подтверждённого снимка дерева.")),
      el("p","hint",t(
      "Verified blobs belong to this saved tree, not necessarily the latest HEAD. No code was run. Missing evidence does not rule out a feature.",
      "Проверенные blob принадлежат этому сохранённому дереву, не обязательно последнему HEAD. Код не запускался. Отсутствие свидетельств не исключает функцию.")),controls);
    const limits=[];
    if(!data.coverage_complete)limits.push(t("Coverage is incomplete.","Покрытие неполное."));
    if(data.tree_pending||data.tree_state&&data.tree_state!=="ready")limits.push(t("Tree refresh pending or unsuccessful; showing a saved snapshot if available.","Обновление дерева ожидается или не завершилось успешно; показан сохранённый снимок, если он есть."));
    if(!data.tree_complete)limits.push(t("File index missing or incomplete.","Индекс файлов отсутствует или неполный."));
    if(data.total>data.reviewed||data.partial||data.limited)limits.push(t("Some material or connections were omitted due to review limits.","Из-за ограничений выборки часть материалов или связей пропущена."));
    if(!data.code)limits.push(t("No source code was analyzed. Behaviour is unverified.","Исходный код не разобран. Поведение не проверено."));
    if(limits.length)content.append(el("p","hint",limits.join(" ")));
    const flow=el("section","box",el("h3","",t("Component and data access map","Связи компонентов и доступ к данным")));
    if(data.edges.length) {
      flow.append(el("p","hint",t("Arrows show references or dependencies. Execution order and actual data transfers require verification.",
        "Стрелки обозначают ссылки и зависимости. Порядок исполнения и фактическую передачу данных нужно проверить.")));
      for(const [from,to,verb,ref] of data.edges) {
        flow.append(el("div","arch-edge",el("div","",badge(verbs[verb])," ",el("code","",from)," → ",el("code","",to)),evidence(ref)));
      }
    } else flow.append(el("p","hint",t("No supported imports, SQL operations or Compose links found in the sample.",
      "В выборке не обнаружены распознаваемые импорты, операции SQL или зависимости Compose.")));
    const grid=el("div","arch-grid");
    for(const [id,label] of Object.entries(layers)) {
      const items=data.signals.filter(s=>s.layer===id);
      if(!items.length)continue;
      const section=el("section","",el("h3","",label));
      for(const item of items) {
        const name=Object.hasOwn(names,item.name)?names[item.name]:item.name;
        section.append(el("div","arch-signal",el("strong","",name),item.proof.map(evidence)));
      }
      grid.append(section);
    }
    if(data.unverified_signals?.length) {
      const hints=el("section","box",el("h3","",t("Unverified metadata and path hints","Непроверенные метаданные и подсказки по путям")));
      for(const item of data.unverified_signals)hints.append(el("p","hint",names[item.name]||item.name," · ",layers[item.layer]||item.layer));
      content.append(hints);
    }
    if(grid.childElementCount)content.append(el("section","box",el("h3","",t("Likely layers and supporting evidence","Возможные слои и основания")),
      el("p","hint",t("Paths suggest roles. Expand a file and line number to inspect the saved text.","Имена файлов подсказывают роли. Нажмите на путь с номером строки, чтобы открыть фрагмент.")),grid));
    content.append(flow,adaptation(data));
  }

  async function load() {
    loaded=true;
    content.replaceChildren(el("p","hint",t("Reading the local archive…","Читаем локальный архив…")));
    try {
      const data=await api(endpoint);
      if(rev===revision)render(data);
    } catch {
      loaded=false;
      content.replaceChildren(el("p","bad",t("Analysis unavailable.","Разбор недоступен.")),button(t("Retry","Повторить"),load));
    }
  }
  panel.ontoggle=()=>{if(panel.open&&!loaded)load();};
  if(location.hash.startsWith("#architecture/"))panel.open=true;
  return panel;
}
