// Daily, local-only recommendations. Store only selection IDs and user ratings.
async function recommendView(rev) {
  const f=filters.recommend??={profile:"",mark:"",day:"",page:0};
  if(!state.profiles.some(p=>p.id===f.profile))f.profile="";
  const marks=new Map([
    ["interesting",t("Interested","Интересно")],
    ["later",t("Review later","Изучить позже")],
    ["using",t("Already using","Уже использую")],
    ["skip",t("Not a fit","Не подходит")]
  ]);
  const cleared=t("Mark removed","Отметка снята");
  const historyTitle=t("Rating history","История отметок");
  const today=t("Today’s picks","Подборка дня");
  const dayLabel=d=>new Date(d+"T00:00:00+03:00").toLocaleDateString(locale,
    {timeZone:"Europe/Moscow",day:"numeric",month:"long",year:"numeric"});
  const board=el("div","recommend");
  const controls=el("section","panel pad rec-controls");
  const results=el("div","rec-results");
  const message=el("div","hint rec-status");
  message.setAttribute("role","status");
  board.append(title(tabs.recommend),controls,message,results);
  main.append(board);

  function chooseProfile() {
    const profile=select([["",t("All profiles","Все профили")],...state.profiles.map(p=>[p.id,p.title])],f.profile);
    profile.onchange=()=>{f.profile=profile.value;f.day="";f.page=0;render()};
    return el("label","",t("Profile","Профиль"),profile);
  }
  function toolbar(data) {
    const choices=new Map([["",today],...marks,["history",historyTitle]]);
    const tabs=el("div","flex rec-tabs");
    tabs.setAttribute("role","group");
    tabs.setAttribute("aria-label",t("Filter by rating","Фильтр по отметке"));
    for(const [key,text] of choices){
      const active=f.mark===key&&!f.day;
      const b=button(text,()=>{f.mark=key;f.day="";f.page=0;render()},active?"active":"");
      b.setAttribute("aria-pressed",String(active));
      tabs.append(b);
    }
    const days=select([["",t("Select a date","Выберите дату")],...data.days.map(d=>[d,dayLabel(d)])],f.day);
    days.disabled=!data.days.length;
    days.onchange=()=>{f.day=days.value;f.mark="";f.page=0;render()};
    const hint=t("Each day we pick up to ten profile matches. Unseen projects come first. We alternate profiles, favor current profile evidence, practical utility and novelty, then scores. We avoid documented family repeats when alternatives are available. Missing evidence is not proof of irrelevance.",
      "До десяти находок в день по московскому времени. Сначала показываем новые для вас проекты. Чередуем профили, учитываем текущие подтверждения совпадения, практическую пользу, новизну и баллы. По возможности избегаем повторов подтверждённых семейств. Недостаток данных не доказывает нерелевантность.");
    const note=t("A rating keeps the project out of future picks across all profiles until you remove it. Within a profile, shared topics from Interested and Already using raise the ranking by up to 3 points, Not a fit lowers it by up to 3. Review later is neutral. Saved lists keep their order.",
      "Отмеченные проекты останутся в сохранённых списках. Пока отметка действует, в новые подборки они не попадут ни по одному профилю. Внутри профиля общие темы с отметками «Интересно» и «Уже использую» повышают оценку при отборе до 3 баллов, «Не подходит» снижает до 3. «Изучить позже» не влияет на темы. Порядок в архиве сохраняется.");
    controls.replaceChildren(el("div","rec-selects",chooseProfile(),
      el("label","",t("Past picks","Архив подборок"),days),
      el("details","",el("summary","",t("How it works","Как устроен отбор")),el("p","hint",hint),el("p","hint",note))),
      tabs);
  }

  function card(p,n){
    const history=p.history||[],mark=history[0]?.mark;
    const article=el("article","panel pad rec-card");
    article.dataset.project=String(p.id);
    const group=el("div","flex rec-actions");
    group.setAttribute("role","group");
    group.setAttribute("aria-label",t("Rate ","Отметить ")+p.name);
    const commit=async (choice,b)=>{
      if(board.getAttribute("aria-busy")==="true")return;
      const top=group.getBoundingClientRect().top;
      const index=Array.from(group.children).indexOf(b);
      const expanded=Array.from(results.querySelectorAll(".rec-report[open]"),x=>x.closest("article").dataset.project);
      board.setAttribute("aria-busy","true");
      board.querySelectorAll("button,select").forEach(x=>{if(!x.disabled){x.disabled=true;x.dataset.recBusy="1"}});
      const label=b.textContent;
      b.textContent=t("Saving…","Сохраняем…");
      try{
        const v=await api("recommend",{project_id:p.id,mark:choice});
        if(rev!==revision)return;
        if(!v.ok||v.mark!==choice||v.project_id!==p.id)throw Error(t("No confirmation","Нет подтверждения"));
        show(choice?marks.get(choice):cleared);
        await render();
        if(revision!==rev+1)return;
        const cards=Array.from(main.querySelectorAll(".rec-card"));
        for(const item of cards){
          if(expanded.includes(item.dataset.project))item.querySelector(".rec-report").open=true;
        }
        const item=cards.find(x=>x.dataset.project===String(p.id))||cards[Math.min((n-1)%10,cards.length-1)];
        const actions=item?.querySelector(".rec-actions");
        if(actions){
          window.scrollBy(0,actions.getBoundingClientRect().top-top);
          (actions.children[index]||actions.firstElementChild).focus({preventScroll:true});
        }
      }catch(e){
        if(rev!==revision)return;
        board.setAttribute("aria-busy","false");
        board.querySelectorAll("[data-rec-busy]").forEach(x=>{x.disabled=false;delete x.dataset.recBusy});
        b.textContent=label;
        show(t("Could not save. ","Не удалось сохранить. ")+e.message,true);
      }
    };
    for(const [key,text] of marks){
      const b=button(text,()=>commit(key===mark?null:key,b),mark===key?"active":"");
      b.setAttribute("aria-pressed",String(mark===key));
      group.append(b);
    }
    if(mark){
      const undo=button(t("Remove rating","Снять отметку"),()=>commit(null,undo),"flat");
      group.append(undo);
    }
    const profiles=p.matches.map(id=>profileName(id));
    const reasons=p.score.profile_matches||{};
    const chosen=f.profile||p.matches.find(id=>reasons[id]?.terms?.length)||p.matches.find(id=>p.terms?.[id]);
    const reason=chosen&&reasons[chosen];
    const why=reason?.terms?.length?profileName(chosen)+" · "+matchNote(reason):
      p.terms?.[chosen]?profileName(chosen)+" · "+t("Matched term","Условие профиля")+" «"+p.terms[chosen]+"»":profiles.join(" · ");
    const setup=p.signals?.docker?t("Docker files detected. Check ports, storage and credentials in a separate environment.","Найдены файлы Docker. В отдельном окружении проверьте порты, хранилище и необходимые ключи."):
      p.signals?.quickstart?t("A quick start is available. Check versions and required services.","Есть инструкция быстрого запуска. Проверьте версии зависимостей и необходимые сервисы."):
      t("Check which runtime and services the project needs before installation.","Перед установкой выясните, какое окружение и сервисы нужны проекту.");
    const integration=reason?.adapt?t("For adaptation, compare the matched feature with your workflow and identify missing steps.","Для адаптации сопоставьте найденную функцию со своим сценарием и выделите недостающие шаги."):
      p.signals?.examples?t("Use the example to compare inputs and outputs with your own data formats.","На примере из проекта сравните входные и выходные данные с вашими форматами."):
      t("Check the documented interfaces and compare input and output formats with your tools.","Проверьте доступные интерфейсы и сравните форматы входных и выходных данных со своими инструментами.");
    const names=el("div","flex",el("span","rec-index",num(n)),projectLink(p),
      p.score.category?category(p):null,mark?badge(marks.get(mark),"info"):null);
    const meta=el("div","meta",link(p.url,[srcName(p.source)||t("Source","Источник"),icon("arrow")]),
      p.language?el("span","",p.language):null,el("span","",date(p.seen)),p.score.growth>0?badge(t("7-day growth ","Рост за 7 дней ")+delta(p.score.growth),"good"):null);
    const report=el("details","rec-report",
      el("summary","",t("Setup, integration and risks","Запуск, интеграция и риски")),
      el("p","",p.score.utility||t("Check the installation instructions and supported interfaces.","Проверьте инструкцию запуска и доступные интерфейсы.")),
      el("p","",t("License · ","Лицензия · ")+(p.license||"—")+" · "+licenseHint(p.license)),
      p.score.risks?.length?el("ul","",p.score.risks.map(x=>el("li","",x))):null,
      el("h3","",t("What to verify","Что проверить")),
      el("p","",setup+" "+integration),
      el("ul","",(p.score.checks||[]).map(x=>el("li","",x))),
      profiles.length>1?el("p","hint",profiles.join(" · ")):null,
      link("#project/"+p.id,t("Open project","Открыть карточку")));
    function review(key,caption) {
      const overview=key==="utility"&&language==="ru"&&p.overview_ru;
      const answer=overview?null:p.answers?.[key];
      const commercial=key==="commercial";
      const body=overview||answer?.hypothesis||(commercial?p.score.commercial:p.description);
      const note=overview?"Вывод модели по текущим данным · не проверено запуском":answer?.version==="catalog/2-insufficient"?t("Not enough data","Недостаточно данных"):
        answer?t("Ollama hypothesis","Гипотеза Ollama"):commercial?t("Scoring report","Оценка по признакам"):t("Source description","Описание источника");
      return el("div","rec-review",
        el("h3","",caption,commercial&&p.score.commercial_points!=null?badge(num(p.score.commercial_points)+" / 10"):null),
        el("p","",body||t("Needs verification","Требуется проверка")),
        answer?.unknown?el("p","hint",answer.unknown):null,
        el("div","hint",note+(answer?" · "+date(answer.at):"")));
    }
    article.append(el("div","row rec-top",names,score(p)),meta,
      el("div","rec-why",el("strong","",t("Profile match","Совпадение с профилем"))," · ",why||t("No current matches","Сейчас совпадений нет")),
      ...Object.entries(p.topic_signal||{}).map(([id,n])=>el("div","hint",t("Current topic adjustment · ","Сейчас по вашим отметкам · ")+profileName(id)+" · "+(n>0?"+":"")+n)),
      el("div","rec-reviews",review("utility",t("Use case","Применение")),review("commercial",t("Commercial potential","Коммерческий потенциал"))),
      report,group);
    if(history.length)article.append(el("details","rec-history",el("summary","",historyTitle+" · "+date(history[0].at)),
      history.map(h=>el("p","hint",date(h.at)+" · "+(marks.get(h.mark)||cleared)))));
    return article;
  }

  message.textContent=t("Selecting projects…","Подбираем проекты…");
  const query=new URLSearchParams({profile:f.profile,mark:f.mark,page:f.page});
  if(f.day)query.set("day",f.day);
  const data=f.mark||f.day?await api("recommend?"+query):await api("recommend/day",{profile:f.profile});
  if(rev!==revision)return;
  f.page=data.page;
  toolbar(data);
  const heading=f.mark?marks.get(f.mark)||historyTitle:dayLabel(f.day||data.today);
  message.replaceChildren(el("strong","",heading+" · "+num(data.total)),language==="en"?reportNote():"");
  if(!data.total){
    const msg=f.mark?t("No ratings in this view.","Нет отметок по выбранному фильтру."):
      t("No eligible matches yet. Check your profile or wait for new projects.","Пока нет подходящих проектов. Проверьте настройки профиля или дождитесь новых находок.");
    results.append(empty(el("p","gap",msg),f.mark?button(today,()=>{f.mark="";f.page=0;render()}):link("#settings",tabs.settings,"btn")));
    return;
  }
  results.append(...data.projects.map((p,i)=>card(p,1+i+10*f.page)));
  if(data.total>10){
    const jump=d=>{f.page+=d;window.scrollTo(0,0);render()};
    const prev=button(t("Previous","Назад"),()=>jump(-1)),next=button(t("Next","Далее"),()=>jump(1));
    const pages=Math.ceil(data.total/10);
    prev.disabled=!f.page;next.disabled=f.page+1>=pages;
    results.append(el("div","flex",prev,num(f.page+1)+" / "+num(pages),next));
  }
}
