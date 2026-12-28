// Dependency-free rendering regression for the actual architecture panel.
const {test}=require("node:test");
const assert=require("node:assert/strict");
const fs=require("node:fs");
const path=require("node:path");
const vm=require("node:vm");

class Element {
  constructor(tag, cls, children=[]) {this.tag=tag; this.cls=cls; this.children=[]; this.append(...children);}
  append(...children){this.children.push(...children.flat(Infinity).filter(x=>x!==null&&x!==undefined));}
  replaceChildren(...children){this.children=[];this.append(...children);}
  setAttribute(key,value){this[key]=value;}
  get childElementCount(){return this.children.filter(x=>x instanceof Element).length;}
  get textContent(){return this.children.map(x=>x instanceof Element?x.textContent:String(x)).join(" ");}
  set textContent(value){this.children=[value];}
}
const el=(tag,cls,...children)=>new Element(tag,cls,children);
const source=fs.readFileSync(path.join(__dirname,"../../web/architecture.js"),"utf8");
const tree="c".repeat(40), blob="a".repeat(40);
function fixture(overrides={}) {
  return {
    github:true,reviewed:1,total:4,code:1,manifests:0,paths:7,partial:0,limited:false,
    revision:tree,tree_pending:true,tree_state:"pending",tree_complete:true,coverage_complete:false,
    pending_jobs:2,pending:1,unavailable:1,changed:1,unknown:0,excluded:3,historical:2,unverified_archive:1,
    signals:[{layer:"api",name:"Flask",proof:[{source:"code",path:"app/main.py",line:1,doc:7,revision:tree,blob}]}],
    unverified_signals:[{layer:"stack",name:"OldFramework",proof:[{source:"metadata",path:""}]}],
    edges:[],...overrides
  };
}
async function panel(data) {
  const ctx=vm.createContext({
    el,t:(_en,ru)=>ru,num:String,badge:(label)=>el("span","badge",label),
    button:(label,fn)=>Object.assign(el("button","",label),{onclick:fn}),revision:1,location:{hash:"",search:""},
    api:async endpoint=>{assert.equal(endpoint,"architecture/1");return data;},
    unique:xs=>[...new Set(xs)],bullets:xs=>el("ul","",xs),
    licenseHint:()=>"—"
  });
  vm.runInContext(source,ctx);
  const result=ctx.architecturePanel({id:1,data:{}},1);
  result.open=true; result.ontoggle();
  await new Promise(resolve=>setImmediate(resolve));
  return result;
}
test("incomplete snapshot shows selected counts and separates unverified hints",async()=>{
  const p=await panel(fixture());
  const txt=p.textContent;
  for(const marker of ["Проверено выбранных файлов · 1 / 4","Недоступно · 1","Ожидают · 1","Изменено · 1","Исторические / вне выборки · 2","Непроверенный архив · 1","Покрытие неполное.",tree,"Flask","OldFramework","Непроверенные метаданные и подсказки по путям","Дерево "+tree.slice(0,12),"Blob "+blob.slice(0,12)])
    assert.ok(txt.includes(marker),marker);
  assert.ok(txt.includes("Обновление дерева ожидается"));
  assert.ok(!txt.includes("Разбор недоступен."));
});
test("legacy archive cannot imply complete coverage",async()=>{
  const p=await panel(fixture({revision:null,reviewed:0,total:0,code:0,paths:0,tree_pending:false,tree_state:null,tree_complete:false,signals:[],edges:[],pending:0,unavailable:0,changed:0}));
  assert.ok(p.textContent.includes("Нет подтверждённого снимка дерева."));
  assert.ok(p.textContent.includes("Покрытие неполное."));
  assert.ok(p.textContent.includes("Исходный код не разобран."));
  assert.ok(!p.textContent.includes("Flask"));
});
