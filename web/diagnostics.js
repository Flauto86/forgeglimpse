// Display only locally authored guidance. Never render remote error messages.
function sourceDiagnostics(){
  const advice={
    reddit_token:t("Reddit access is missing. Set REDDIT_TOKEN in the server environment and restart the app, or deselect Reddit.",
      "Нет доступа к Reddit. Укажите REDDIT_TOKEN в окружении сервера и перезапустите приложение или отключите Reddit."),
    rss_config:t("No feeds configured. Add HTTPS feed URLs to scanner.rss in config/settings.toml and restart the app.",
      "Нет RSS-лент. Добавьте HTTPS-адреса в scanner.rss в config/settings.toml и перезапустите приложение."),
    rss_unavailable:t("The feeds are unavailable. Check the public HTTPS URLs and feed format.",
      "Ленты недоступны. Проверьте публичные HTTPS-адреса и формат RSS."),
    age_window:t("Invalid age range. Check the minimum and maximum age in the profile.",
      "Недопустимый возраст проектов. Проверьте границы диапазона в профиле."),
    incomplete:t("Some results are missing. Narrow the search if this persists.",
      "Источник вернул часть данных. Если это повторяется, уточните запрос."),
    http_429:t("HTTP 429 · Request limit reached. Wait for the next scan.",
      "HTTP 429 · Исчерпан лимит запросов. Дождитесь следующего обхода."),
    rate_limit:t("Request limit reached. Wait for the next scan. Repeated searches may extend the delay.",
      "Достигнут лимит запросов. Дождитесь следующего обхода. Частые повторы могут продлить ограничение."),
    github_422:t("HTTP 422 · GitHub rejected the parameters. Since beta.9, dates before 1970 are adjusted automatically. If this recurs, check the search phrases.",
      "HTTP 422 · GitHub отклонил параметры запроса. С beta.9 даты до 1970 года корректируются автоматически. Если ошибка повторится, проверьте поисковые фразы."),
    http_422:t("HTTP 422 · The service rejected request parameters. Check search terms, dates and filters.",
      "HTTP 422 · Сервис отклонил параметры запроса. Проверьте поисковые фразы, даты и фильтры."),
    http_401:t("HTTP 401 · Authentication failed. Check the access token on the server.",
      "HTTP 401 · Ошибка авторизации. Проверьте токен доступа на сервере."),
    http_403:t("HTTP 403 · Access denied. Check API permissions and quotas.",
      "HTTP 403 · В доступе отказано. Проверьте права и лимиты API."),
    http_404:t("HTTP 404 · Resource not found. Check that the tracked address still exists.",
      "HTTP 404 · Ресурс не найден. Проверьте адрес в списке наблюдения."),
    upstream:t("The service reported a server error. Wait for the next scan.",
      "Сервис сообщил о внутренней ошибке. Дождитесь следующего обхода."),
    network:t("Connection failed. Check the server’s network access to the source.",
      "Ошибка подключения. Проверьте доступ к источнику с сервера."),
    timeout:t("The request timed out. Check connectivity if this persists.",
      "Время ожидания истекло. Если ошибка повторится, проверьте соединение."),
    size:t("A file or response exceeded the size limit. Check the original at the source.",
      "Файл или ответ превысил лимит размера. Откройте оригинал на сайте источника."),
    releases:t("Release data is incomplete. Check Releases on GitHub.",
      "Данные о выпусках неполны. Проверьте раздел Releases на GitHub."),
    details:t("Some repository details are missing. See the repository on GitHub.",
      "Получены не все сведения о репозитории. Проверьте их на GitHub."),
    unknown:t("Could not verify all results. Check the app log for this scan time.",
      "Проверить все результаты не удалось. Посмотрите журнал приложения за время обхода.")
  };
  const scope={
    periodic:t("Scheduled scan","Плановый обход"),
    manual:t("Manual check","Ручная проверка"),
    latest:t("Latest check","Последняя проверка")
  };
  const area=el("div","diagnostics");
  const body=el("div");
  const heading=el("h3","",t("Source diagnostics","Диагностика источников"));
  const refresh=button(t("Refresh status","Обновить статус"),load,"flat");
  area.append(el("div","row",heading,refresh),body);
  body.setAttribute("aria-live","polite");
  function draw(data){
    const next=data.running?t("Scheduled scan in progress","Идёт плановый обход"):
      data.next_at?t("Next scheduled attempt around ","Следующая плановая попытка около ")+date(data.next_at)+t(" MSK"," МСК"):
      t("Finish setup to start scheduled scans.","Завершите настройку для запуска плановых обходов.");
    const schedule=el("div","meta",icon("clock"),next);
    if(state.sources.includes("github"))schedule.append(link("#growth",
      t("GitHub activity queue ↗","Очередь замеров GitHub ↗")));
    body.replaceChildren(schedule);
    const errors=data.checks.filter(c=>Object.keys(c.reasons).length);
    if(!errors.length){
      body.append(el("p","hint",data.periodic_at?
        t("No source errors recorded for enabled sources on the last scheduled scan.","В последнем плановом обходе ошибок включённых источников не зарегистрировано."):
        t("No completed scheduled scans yet.","Завершённых плановых обходов пока нет.")));
      return;
    }
    const bySource=new Map();
    for(const check of data.checks){
      if(!bySource.has(check.source))bySource.set(check.source,[]);
      bySource.get(check.source).push(check);
    }
    for(const [source,checks] of bySource){
      if(checks.every(c=>!Object.keys(c.reasons).length))continue;
      const details=el("div");
      for(const c of checks){
        const issues=Object.entries(c.reasons);
        const when=el("div","meta",scope[c.scope]+" · "+date(c.at));
        details.append(when);
        if(!issues.length){
          when.append(status("ok"));
          continue;
        }
        for(const [key,count] of issues){
          const reason=source==="github"&&key==="http_422"?"github_422":key;
          details.append(el("p","",advice[reason]||advice.unknown,count>1?badge("× "+num(count),"warn"):null));
        }
      }
      body.append(el("div","diagnostic-row",el("strong","",srcName(source)),details));
    }
    body.append(el("p","hint",t("The estimate is for the next general scan with saved settings. Individual checks can run separately. API limits can delay recovery.",
      "Это оценка для общего обхода с сохранёнными настройками. Отдельные проверки идут независимо. Ограничения API могут сохраняться дольше.")));
  }
  async function load(){
    refresh.disabled=true;
    body.replaceChildren(el("p","hint",t("Loading diagnostics…","Загрузка диагностики…")));
    try{draw(await api("diagnostics"))}
    catch{body.replaceChildren(el("p","bad",t("Unable to load diagnostics. Refresh the status to retry.",
      "Диагностика недоступна. Обновите статус для повторной попытки.")))}
    finally{refresh.disabled=false}
  }
  load();
  return area;
}
