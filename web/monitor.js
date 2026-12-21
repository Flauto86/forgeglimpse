function radarSources(){
  const panel=el("details","panel pad monitor",el("summary","",t("Open source discovery and monitoring","Поиск и мониторинг open source")));
  const body=el("div",""),summary=el("span","hint");
  panel.firstChild.append(summary);panel.append(body);
  const failures={limited:t("Rate limit","Лимит запросов"),unavailable:t("Unavailable","Недоступен"),partial:t("Partial","Частично"),
    denied:t("Access denied","Нет доступа"),storage:t("Write failed","Ошибка записи")};
  async function load(){
    try{
      const d=await api("radar/sources");
      const errors=d.items.filter(x=>x.problem).length,ok=d.items.filter(x=>x.success_at&&!x.problem).length;
      summary.textContent=d.enabled?" · "+t("Checked ","Проверено ")+ok+"/"+d.items.length+(errors?t(" · gaps "," · с пробелами ")+errors:""):t(" · paused"," · на паузе");
      const toggle=button(d.enabled?t("Pause search","Приостановить поиск"):t("Resume search","Возобновить поиск"),async()=>{
        toggle.disabled=true;
        try{await api("radar/sources",{enabled:!d.enabled});await load()}
        catch(e){toggle.disabled=false;body.prepend(el("p","bad",e.message))}
      });
      const rows=d.items.map(s=>el("tr","",el("td","",srcName(s.source)),
        el("td","",s.phrase||"—",el("div","hint",t("Next · ","Далее · ")+s.next)),
        el("td","",s.problem?badge(failures[s.problem]||s.problem,"warn"):s.success_at?badge(t("Checked","Проверено"),"ok"):badge(t("Waiting","В ожидании")),
          s.attempted_at?el("div","hint",date(s.attempted_at)+" · "+num(s.hits)):null),
        el("td","",date(s.success_at),s.retry_at?el("div","hint",t("Retry after ","Повтор после ")+date(s.retry_at)):null)));
      body.replaceChildren(el("p","hint",t("Built-in profile. Each scheduled scan rotates public phrases across enabled sources. Counts show search hits before classification. PyPI and RSS use available feed entries. Local indexing continues while search is paused.",
        "Встроенный профиль. При каждом плановом обходе меняем поисковую фразу для каждого включённого источника. Числа показывают результаты до классификации. Для PyPI и RSS проверяем доступные записи ленты. На паузе локальный индекс продолжает обновляться.")),
        el("div","flex",toggle,button(t("Refresh","Обновить"),load)),
        el("div","matrix",table([t("Source","Источник"),t("Query","Запрос"),t("Last attempt · results","Попытка · найдено"),t("Last success","Последний успех")],rows)));
      if(d.gaps.length)body.append(el("details","",el("summary","",t("Recent gaps","Последние пропуски")),
        ...d.gaps.map(g=>el("p","hint",srcName(g.source)+" · "+g.term+" · "+date(g.started_at)+" → "+(g.recovered_at?date(g.recovered_at):t("Open","Ожидает повтора"))))));
    }catch(e){body.replaceChildren(el("p","bad",e.message),button(t("Retry","Повторить"),load))}
  }
  load();return panel;
}

function radarComparison(p,days){
  const root=el("section","trial"),content=el("div","");
  const chosen=new Set(),scope=el("div","scope-list");
  let version=0;
  for(const profile of state.profiles){
    scope.append(el("label","",checkbox(false,profile.title,on=>{if(on)chosen.add(profile.id);else chosen.delete(profile.id);load()}),profile.title));
  }
  root.append(el("p","hint",t("Use the same profiles and dates for both tools. No selection means the entire catalog. Enter only observed results. Nothing is sent to the other tool.",
    "Сравнивайте одинаковые профили и даты. Без выбора берётся весь каталог. Вносите только измеренные данные. Ничего не отправляется другому инструменту.")),
    el("details","",el("summary","",t("Profiles","Профили")),scope),content);
  const fields=[
    ["unique",t("Unique finds","Уникальные находки")],["marked",t("Rated","Оценено")],["useful",t("Useful","Полезных")],
    ["lag",t("Creation to discovery, h","От создания до находки, ч")],["hits",t("Raw hits","Всего до удаления дублей")],
    ["calls",t("API requests","Запросы API")],["seconds",t("Runtime, s","Время работы, с")],["memory",t("Peak RAM, MiB","Пик памяти, МиБ")]];
  const matrix=(head,rows)=>el("div","matrix",table(head,rows.map(cells=>el("tr","",...cells.map(cell=>el("td","",cell))))));
  const period=end=>date(new Date(Date.parse(end)-days*86400000).toISOString())+" → "+date(end);
  function result(x){
    const keys=[["share",t("Useful, %","Полезных, %")],["duplicates",t("Duplicates","Дубли")],...fields];
    const metrics=m=>({...m,share:m.marked?100*m.useful/m.marked:null,duplicates:m.hits==null?null:m.hits-m.unique});
    const local=metrics(x.baseline),other=metrics(x.candidate);
    const rows=keys.map(([key,label])=>{
      const a=local[key],b=other[key],d=a==null||b==null?null:b-a;
      const better=d!=null&&d!==0&&!["hits","marked"].includes(key)&&(["share","unique","useful"].includes(key)?d>0:d<0);
      return [label,num(a),num(b),el("span",better?"good":"",(d>0?"+":"")+num(d))];
    });
    return el("details","trial-row",el("summary","",period(x.until_at)),el("p","",x.evidence),
      matrix([t("Metric","Метрика"),"ForgeGlimpse",p.name,t("Difference","Разница")],rows),
      el("p","hint",t("Difference is the candidate minus ForgeGlimpse. A dash means insufficient data. Shares are compared in percentage points.",
        "Разница равна показателю аналога за вычетом ForgeGlimpse. Прочерк означает нехватку данных. Разница долей в процентных пунктах.")));
  }
  async function load(){
    const rev=++version,profiles=[...chosen].sort().join(","),endpoint="radar/compare/"+p.id;
    content.replaceChildren(el("p","hint",t("Loading…","Загрузка…")));
    try{
      const x=await api(endpoint+"?"+new URLSearchParams({days,profiles}));
      if(rev!==version)return;
      const form=el("form",""),note=el("textarea"),status=el("p","hint"),controls=[{},{}];
      note.required=true;note.maxLength=700;
      const rows=fields.map(([key,label],i)=>{
        const cell=side=>{
          if(side===0&&i<4)return num(x.baseline[key]);
          const field=input("number","");field.min=0;field.placeholder="—";field.required=i<3;
          field.step=["lag","seconds","memory"].includes(key)?"any":"1";
          field.setAttribute("aria-label",label+" · "+(side?p.name:"ForgeGlimpse"));
          controls[side][key]=field;return field;
        };
        return [label,cell(0),cell(1)];
      });
      const submit=el("button","primary",t("Save measurements","Сохранить замеры"));submit.type="submit";
      form.append(el("p","",period(x.until)),matrix([t("Metric","Метрика"),"ForgeGlimpse",p.name],rows),
        el("p","hint",t("Local counts use current profile matches and first discovery. Useful means Interesting or Using. Delay is from known creation dates. Repeated scans are not counted as duplicates.",
          "Локальный подсчёт учитывает текущие совпадения профилей и дату первой находки. Полезные отметки — «Интересно» и «Использую». Задержка считается от известных дат создания. Повторные обходы не считаются дублями.")),
        el("label","",t("How did you measure it? Include a source or experiment notes.","Как измеряли? Укажите источник или условия опыта."),note),submit,status);
      form.onsubmit=async e=>{
        e.preventDefault();
        const [baseline,candidate]=controls.map((cols,i)=>Object.assign(i?{}:{...x.baseline},Object.fromEntries(Object.entries(cols).map(([k,v])=>[k,v.value===""?null:v.valueAsNumber]))));
        if(!note.value.trim()||[baseline,candidate].some(m=>m.unique<m.marked||m.marked<m.useful||(m.hits!=null&&m.hits<m.unique)||(!m.unique&&m.lag!=null))){
          status.textContent=t("Check counts, delays and experiment notes.","Проверьте количество находок, оценки, задержки и описание опыта.");return;
        }
        submit.disabled=true;
        try{
          await api(endpoint,{days:Number(days),profiles,until:x.until,baseline,candidate,evidence:note.value.trim()});
          await load();
          if(version===rev+1){const first=content.querySelector("details");if(first)first.open=true}
        }catch(err){submit.disabled=false;status.textContent=err.message}
      };
      content.replaceChildren(el("h4","",t("Saved comparisons","Сохранённые сравнения")+" · "+x.history.length),...x.history.map(result),form);
    }catch(e){if(rev===version)content.replaceChildren(el("p","bad",e.message),button(t("Retry","Повторить"),load))}
  }
  load();return root;
}
