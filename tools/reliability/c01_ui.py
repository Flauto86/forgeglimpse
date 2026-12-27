"""C01 real-browser fixture: local assets and synthetic responses only."""
from pathlib import Path
from urllib.parse import urlsplit
from copy import deepcopy
from playwright.sync_api import sync_playwright, expect

WEB = Path(__file__).resolve().parents[2] / "web"
ORIGIN = "https://c01.fixture.invalid"
STAMP = "2026-06-15T12:00:00Z"
LATER = "2026-06-16T12:00:00Z"
JS = "\n".join((WEB / name).read_text(encoding="utf-8") for name in
               ("app.js","growth.js","recommend.js","diagnostics.js","architecture.js","radar.js","monitor.js"))
CSS = "\n".join((WEB / name).read_text(encoding="utf-8") for name in
                ("style.css","diagnostics.css","recommend.css","architecture.css","radar.css","monitor.css"))
STATE = {"version":"fixture","setup_complete":True,"profiles":[],"watchlist":[]}
SCORE = {
    "total":0,"category":"заброшенный","category_reason":"archived",
    "score_as_of":LATER,"evidence_as_of":STAMP,"fetched_at":STAMP,
    "source":"github","evidence":"https://example.invalid/saved-evidence",
    "points":{"growth":0,"docs":3},"penalties":{"abandoned":20},
    "reasons":["Документация 3/10 — объём README +3","Архив или больше года без наблюдаемой активности −20"],
    "metrics":{"growth_1d":None,"growth_7d":0,"growth_30d":None,"span_7d_seconds":604800,"baseline_7d":"2026-06-08T12:00:00Z","inactive_days":None},
    "unknowns":"Пропуск показателя означает нехватку данных.",
    "nearest":None,"novelty":"fixture","utility":"fixture","commercial":"fixture","risks":[],"checks":[],
    "evidence_details":{"sources":["github","crates"],"mentions":2,"batch_as_of":STAMP,
                        "readme_as_of":STAMP,"readme_present":True,"partial_errors":["details"],
                        "downloads":{"value":70,"source":"crates","subject":"https://crates.io/crates/fixture",
                                     "evidence":"https://example.invalid/package","as_of":STAMP,"window":"all"}}
}
def fixture(legacy=False):
    score = deepcopy(SCORE)
    if legacy:
        for key in ("category_reason","score_as_of","evidence_as_of","evidence_details"):
            score.pop(key)
    return {"project":{"id":1,"name":"C01 fixture","url":"https://example.invalid/project","source":"github",
                       "last_seen":LATER,"matches":[],"watched":False,"score":score,
                       "data":{"description":"fixture","stars":10,"archived":False,"readme_stale":True,
                               "sources":["npm"],"downloads":999}},
            "history":[],"analyses":[],"documents":[],"tree":None,
            "sources":[{"source":"npm","subject":"<unsafe text>","evidence":"https://example.invalid/latest","fetched_at":LATER}],
            "evidence":score["evidence"]}

def run_case(browser, width, legacy, variant=""):
    long_subject = "<img src=x onerror=alert(1)>" + "A"*250
    context = browser.new_context(viewport={"width":width,"height":844 if width==390 else 900},locale="ru-RU",service_workers="block")
    blocked, errors = [], []
    data=fixture(legacy)
    s=data["project"]["score"]
    if variant=="license":
        s.update(category="перспективный",category_reason="promising",total=65)
        data["project"]["data"]["license"]="unverified-custom-id"
    elif variant=="missing_counter":
        s["evidence_details"]["downloads"]={"value":0,"source":None,"subject":None,"evidence":None,"as_of":None,"window":None}
    elif variant=="legacy_no_metrics":
        s.pop("metrics")
    elif variant=="long_subject":
        s["evidence_details"]["downloads"].update(subject=long_subject,evidence="javascript:alert(1)")
    def handle(route):
        uri=urlsplit(route.request.url)
        path=uri.path
        if uri.scheme!="https" or uri.netloc!="c01.fixture.invalid" or route.request.method!="GET":
            blocked.append(route.request.url)
            return route.abort()
        if path=="/": return route.fulfill(content_type="text/html; charset=utf-8",body=(WEB/"index.html").read_text(encoding="utf-8"))
        if path=="/style.css": return route.fulfill(content_type="text/css; charset=utf-8",body=CSS)
        if path=="/app.js": return route.fulfill(content_type="application/javascript; charset=utf-8",body=JS)
        if path=="/api/state": return route.fulfill(json=STATE)
        if path=="/api/project/1": return route.fulfill(json=data)
        if path=="/favicon.ico": return route.fulfill(status=404,body="")
        blocked.append(route.request.url)
        route.abort()
    context.route("**/*",handle)
    page=context.new_page()
    page.on("pageerror",lambda error:errors.append(str(error)))
    try:
        page.goto(ORIGIN+"/?lang=ru#project/1")
        expect(page.get_by_role("heading",name="C01 fixture",exact=True)).to_be_visible(timeout=10000)
        panel=page.locator("[data-score-explanation]")
        expect(panel).to_be_visible(timeout=3000)
        expect(panel.get_by_role("heading",name="Почему показано?",exact=True)).to_be_visible()
        expect(panel).to_contain_text("Нет сопоставимых данных")
        if variant!="legacy_no_metrics":
            expect(panel).to_contain_text("Измерено: 0")
        else:
            expect(panel).not_to_contain_text("Измерено: 0")
        expect(panel).to_contain_text("Документация 3/10")
        if legacy:
            expect(panel).to_contain_text("Основание категории не сохранено")
            expect(panel).to_contain_text("Дата расчёта не сохранена")
            expect(panel).not_to_contain_text("https://crates.io/crates/fixture")
        else:
            if variant=="license":
                expect(panel).to_contain_text("идентификатор лицензии вне стоп-листа")
                expect(panel).to_contain_text("условия не проверены")
                expect(panel).not_to_contain_text("допустимая лицензия")
            else:
                expect(panel).to_contain_text("Репозиторий был архивирован")
            expect(panel).to_contain_text("Дата расчёта")
            expect(panel).to_contain_text("crates.io")
            if variant=="missing_counter":
                expect(panel).to_contain_text("Наблюдённое значение")
                expect(panel).to_contain_text("Не сохранено")
                assert not panel.evaluate("(el) => [...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim() === 'null')")
            elif variant=="long_subject":
                expect(panel).to_contain_text(long_subject)
                assert panel.locator("img").count()==0
                assert panel.locator("a[href^='javascript:']").count()==0
            else:
                expect(panel).to_contain_text("https://crates.io/crates/fixture")
            expect(panel).not_to_contain_text("999")
            expect(panel).not_to_contain_text("npm")
        expect(page.get_by_role("heading",name="Последние сохранённые источники",exact=True)).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth"),"horizontal overflow"
        assert not errors, errors
        assert not blocked, blocked
        print(f"PASS viewport={width} legacy={legacy} no external requests")
    finally:
        context.close()

if __name__=="__main__":
    failures=[]
    with sync_playwright() as pw:
        browser=pw.webkit.launch(headless=True)
        try:
            for width,legacy,variant in ((390,False,""),(1280,False,""),(390,True,""),
                    (390,False,"license"),(390,False,"missing_counter"),(390,True,"legacy_no_metrics"),(390,False,"long_subject")):
                try: run_case(browser,width,legacy,variant)
                except Exception as exc:
                    failures.append(f"viewport={width}, legacy={legacy}, variant={variant}: {exc}")
                    print(f"FAIL {failures[-1]}")
        finally:
            browser.close()
    if failures: raise SystemExit(1)
