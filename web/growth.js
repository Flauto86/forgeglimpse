// GitHub growth rankings and the combined priority list.
function growthView(rev){
  const view=filters.growth??={metric:"picks",days:7};
  const labels={
    picks:t("Priority picks","Подборка"),
    stars:t("Stars gained","Прирост звёзд"),
    percent:t("Star growth, %","Рост звёзд, %"),
    commits:t("Commits","Коммиты"),
    prs:t("New PRs","Новые PR")
  };
  const statuses={
    done:[t("Processed","Обработан"),"good"],
    current:[t("In progress","На проверке"),"info"],
    pending:[t("Queued","В очереди"),""],
    failed:[t("Failed","Ошибка"),"bad"],
    new:[t("New","Новый"),""]
  };
  const period=d=>num(d)+t(" days"," дней");
  const format=(metric,value)=>{
    if(metric==="percent")return value>0&&value<0.001?"< "+num(0.001)+"%":delta(value)+"%";
    return metric==="stars"?delta(value):num(value);
  };
  const page=el("div","growth");
  const stamp=el("div","meta");
  const queue=el("div","flex");
  const content=el("div");
  const warning=el("div","bad gap");
  warning.setAttribute("role","alert");
  warning.hidden=true;
  const loading=el("div","empty",t("Loading rankings…","Загружаем рейтинги…"));
  loading.setAttribute("role","status");
  page.append(title(t("GitHub growth","Рост на GitHub"),queue),stamp,warning,content);
  main.append(page);
  let data;

  function queueState(p){
    const [label,color]=statuses[p.status]||statuses.new;
    const status=badge(label,color);
    if(p.status==="done"||p.status==="new")return status;
    const a=link("#queue/"+p.id,status);
    a.title=t("Open in AI queue","Открыть в очереди ИИ");
    return a;
  }

  function settings(){
    const limit=select([["50",t("Top 50","Топ-50")],["100",t("Top 100","Топ-100")]],String(data.limit));
    const save=button(t("Save","Сохранить"),async()=>{
      const requested=Number(limit.value);
      limit.disabled=save.disabled=true;
      save.textContent=t("Saving…","Сохраняем…");
      try{
        const result=await api("growth",{limit:requested});
        if(rev!==revision)return;
        if(!result.ok||result.limit!==requested)throw Error(t("Limit not confirmed","Лимит не подтверждён"));
        show(t("Priority limit saved","Лимит подборки сохранён"));
        await load();
      }catch(e){
        if(rev!==revision)return;
        limit.disabled=save.disabled=false;
        save.textContent=t("Save","Сохранить");
        show(t("Could not save. ","Не удалось сохранить. ")+e.message,true);
      }
    },"primary");
    save.disabled=true;
    limit.onchange=()=>{save.disabled=Number(limit.value)===data.limit};
    const stat=(text,n)=>el("div","stat",el("div","meta",text),el("strong","",num(n)));
    return el("section","stats growth-summary",
      stat(t("Repositories seen in 7 days","Репозиториев за 7 дней"),data.coverage),
      stat(t("Priority picks","В подборке"),data.picks.length),
      stat(t("Picks processed","Из них обработано"),data.picks.filter(p=>p.status==="done").length),
      el("div","stat growth-limit",el("label","",t("Priority limit","Лимит подборки"),limit),save));
  }

  function activitySummary(){
    const q=data.activity_queue;
    const percent=data.coverage?num(Math.round(10000*data.activity_count/data.coverage)/100)+"%":"—";
    const labels={
      ready:t("Waiting for first check","Ожидание первой проверки"),
      checking:t("Checking a repository","Проверяем репозиторий"),
      limited:t("Waiting for API quota","Ожидание лимита API"),
      reserved:t("Quota reserved for discovery","Резерв запросов для основного обхода"),
      partial:t("Last check incomplete","Последняя проверка частичная"),
      error:t("Last check failed","Последняя проверка не удалась"),
      missing:t("Last repository unavailable","Последний репозиторий недоступен"),
      ok:t("Last check complete","Последняя проверка завершена")
    };
    const summary=el("div","row",
      el("strong","",t("Commit or PR data · ","Данные по коммитам или PR · ")+num(data.activity_count)+" / "+num(data.coverage)+" ("+percent+")"),
      el("span","hint",t("Updated in 24 h · ","За последние сутки обновлено · ")+num(data.activity_fresh)));
    const details=el("div","meta",
      el("span","",t("Latest measurement · ","Последний замер · ")+date(data.activity_latest)),
      el("span","",t("Due · ","Ожидают проверки · ")+num(q.due)+" / "+num(q.total)));
    if(!q.enabled){
      details.append(badge(t("Statistics collection disabled","Сбор статистики выключен"),"warn"));
    }else if(q.total){
      details.append(badge(labels[q.state]||labels.ready,["error","missing","limited"].includes(q.state)?"warn":""));
      if(q.next_at&&q.state!=="checking")details.append(el("span","",t("Next check no earlier than ","Следующая проверка не раньше ")+date(q.next_at)));
      if(q.remaining!=null)details.append(el("span","",t("Last known API quota · ","Остаток запросов при проверке · ")+num(q.remaining)));
    }
    return el("section","panel pad",summary,details);
  }

  function draw(){
    const {picks,coverage,as_of,oldest,paused,online}=data;
    const times=el("div","meta",icon("clock"),t("Latest snapshot · ","Последний снимок · ")+date(as_of));
    if(oldest)times.append(el("span","",t("First snapshot · ","Первый снимок · ")+date(oldest)));
    stamp.replaceChildren(times);
    queue.replaceChildren();
    if(!online||paused)queue.append(!online?badge(t("Worker offline","Обработчик недоступен"),"bad"):
      badge(t("Pause enabled","Пауза включена"),"warn"));
    queue.append(link("#queue",[icon("queue"),tabs.queue],"btn"));

    const group=name=>{
      const g=el("div","flex growth-group");
      g.setAttribute("role","group");g.setAttribute("aria-label",name);
      return g;
    };
    const metrics=group(t("Ranking","Рейтинг")),periods=group(t("Period","Период"));
    const summary=el("div","growth-summary-line");
    summary.setAttribute("role","status");
    const results=el("div");
    for(const [key,label] of Object.entries(labels)){
      metrics.append(button(label,()=>{view.metric=key;refresh()}));
    }
    for(const days of [7,30]){
      periods.append(button(period(days),()=>{view.days=days;refresh()}));
    }
    content.replaceChildren(settings(),activitySummary(),el("section","panel",el("div","row growth-tabs",metrics,periods),summary,results));
    function activate(group,index){
      Array.from(group.children).forEach((b,i)=>{
        b.setAttribute("aria-pressed",String(i===index));
        b.classList.toggle("active",i===index);
      });
    }
    function refresh(){
      const {metric,days}=view;
      const combined=metric==="picks";
      const list=data.lists.find(x=>x.days===days&&x.metric===metric)??{rows:[],eligible:0};
      const rows=combined?picks:list.rows;
      periods.hidden=combined;
      activate(metrics,Object.keys(labels).indexOf(metric));
      activate(periods,days===7?0:1);
      summary.replaceChildren(combined?
        el("p","",t("Projects are picked in turn from eight rankings. Each appears once. Ollama reviews pending picks before continuing through the catalog. This keeps any pause in effect.",
          "Проекты отбираются по очереди из восьми рейтингов без дублей. Ollama сначала проверяет ожидающие проекты из подборки, затем продолжает обход каталога. Пауза сохраняется.")):
        el("div","row",el("strong","",t("Measured · ","Есть данные · ")+num(list.eligible)+" / "+num(coverage)),
          el("span","",t("Shown · ","В рейтинге · ")+num(rows.length))));
      results.replaceChildren();
      if(!rows.length){
        const noData=combined?!data.lists.some(x=>x.eligible):!list.eligible;
        const msg=!coverage?t("No GitHub snapshots in the past 7 days","Нет снимков GitHub за последние 7 дней"):
          noData?t("Waiting for measurements","Пока недостаточно данных"):
          t("No positive values in this period","За этот период нет положительных значений");
        results.append(el("div","growth-empty",el("h2","",msg),el("p","hint",
          !coverage?t("Enable GitHub in Settings and wait for the next scan.","Проверьте, включён ли GitHub в настройках, и дождитесь сканирования."):
          !noData?t("Only positive growth or activity appears here.","В рейтинг попадают только проекты с положительным ростом или активностью."):
          metric==="commits"||metric==="prs"?
            t("Counts appear once the activity check covers the entire period.","Число событий появится после замера за весь период."):
          combined?t("Star growth requires snapshots 7 or 30 days apart. Commit and PR data comes from background checks.",
            "Для роста звёзд нужны снимки с интервалом 7 или 30 дней. Данные по коммитам и новым PR появятся после фоновых проверок."):
          t("This ranking needs two snapshots about "+period(days)+" apart.","Нужны два снимка с интервалом около "+period(days)+".")+
            (metric==="percent"?t(" The initial star count must be above zero."," Для расчёта процента нужна хотя бы одна звезда на начало периода."):""))));
        return;
      }
      const starMetric=metric==="stars"||metric==="percent";
      const columns=combined?[t("Why selected","Причины отбора"),"Ollama"]:
        [labels[metric],t("Observation period","Период наблюдения")];
      const max=rows[0].value;
      const cells=rows.map((p,i)=>{
        const rank=el("td","growth-place",num(i+1));
        const project=el("td","",projectLink(p));
        let measure,detail;
        if(combined){
          const reasons=p.reasons.map(r=>{
            const caption=labels[r.metric]+" · "+period(r.days)+" · #"+num(r.rank);
            return button([caption,el("strong","",format(r.metric,r.value))],()=>{
              view.metric=r.metric;view.days=r.days;refresh();
              const target=results.querySelectorAll("tbody tr")[r.rank-1];
              if(target){target.tabIndex=-1;target.focus({preventScroll:true});target.scrollIntoView({block:"nearest"})}
            },"growth-reason");
          });
          const values=el("div","flex",reasons.slice(0,2));
          if(reasons.length>2)values.append(el("details","",
            el("summary","",t("More · ","Ещё · ")+num(reasons.length-2)),el("div","flex",reasons.slice(2))));
          measure=el("td","",values);
          detail=el("td","",queueState(p));
        }else{
          const value=format(metric,p.value);
          const meter=el("meter");
          meter.max=max;meter.value=p.value;
          meter.setAttribute("aria-label",labels[metric]+" · "+p.name);
          meter.setAttribute("aria-valuetext",value);
          measure=el("td","growth-value",el("strong","pos",value),meter);
          detail=el("td","hint",p.base_at?date(p.base_at)+" → "+date(p.at):date(p.at));
          if(starMetric&&p.base!=null&&p.stars!=null)
            detail.append(el("div","",t("Stars · ","Звёзды · ")+num(p.base)+" → "+num(p.stars)));
        }
        return el("tr","",rank,project,measure,detail);
      });
      results.append(table(["#",t("Repository","Репозиторий"),...columns],cells,
        combined?"growth-list growth-picks":"growth-list"));
      if(!combined)results.append(el("p","hint bar",starMetric?
        t("Only positive gains between observed snapshots count. Percentage growth requires a nonzero baseline.",
          "Учитывается положительный прирост между снимками. При нуле звёзд в начале периода рост в процентах не рассчитывается."):
        t("Counts use measurements from the past 7 days. Missing measurements are excluded.",
          "Учитываются замеры за последние 7 дней. Проекты без измерений исключены.")));
    }
    refresh();
  }

  async function load(){
    warning.hidden=true;
    content.replaceChildren(loading);
    try{
      data=await api("growth");
      if(rev===revision)draw();
    }catch(e){
      if(rev!==revision)return;
      warning.hidden=false;
      warning.textContent=t("Unable to load rankings. ","Не удалось загрузить рейтинги. ")+e.message;
      content.replaceChildren(button(t("Try again","Повторить"),load));
    }
  }
  return load();
}
