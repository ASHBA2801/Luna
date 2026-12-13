const schema = /*SETTINGS_SCHEMA*/;
const groups = [...new Set(schema.map(row => row[0])), "About Luna"];
const inputs = new Map(), cards = new Map();
let category = groups[0], lastProvider = "", prefs = {}, bookmarkSnapshot;
const create = (tag, text) => {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
};
function action(label, handler) {
  const button = create("button",label);
  button.className = "action-button";
  button.onclick = handler;
  return button;
}
function filterSettings() {
  const term = el("filter").value.trim().toLowerCase();
  let any = false;
  for (const [group,{section,card,button}] of cards) {
    button.setAttribute("aria-current", String(!term && category === group));
    let match = false;
    for (const row of card.children) {
      row.hidden = term ? !(group+" "+row.textContent+" "+(row.dataset.keywords || "")).toLowerCase().includes(term) : group !== category;
      match ||= !row.hidden;
    }
    section.hidden = !match;
    any ||= match;
  }
  el("noMatches").hidden = any;
}
for (const [index,group] of groups.entries()) {
  const button = create("button");
  button.append(icon(["moon","user","search","info","gear","info"][index]),group);
  button.onclick = () => {category=group;el("filter").value="";filterSettings();};
  el("categories").append(button);
  const section = create("section"),card=create("div");
  card.className="card";
  section.append(create("h2",group),card);
  el("sections").append(section);
  cards.set(group,{section,card,button});
}
el("filter").oninput = filterSettings;
function rowFor(group,label) {
  const row=create("div");
  row.className="setting-row";
  if(label) row.append(create("label",label));
  cards.get(group).card.append(row);
  return row;
}
const models=create("datalist");models.id="models";document.body.append(models);
let dynamicModels={};
for(const [group,key,label,initial,spec] of schema) {
  const choice=Array.isArray(spec) && typeof initial==="string";
  const control=create(choice?"select":spec==="pages"?"textarea":"input");
  const row=rowFor(group,label);
  control.id="pref-"+key;
  row.firstChild.htmlFor=control.id;
  row.append(control);
  if(key==="savePasswords") {
    const help=create("small","WebView2 can save and autofill passwords for this profile. Use Clear browsing data to remove saved passwords.");
    help.id="password-saving-help";
    control.setAttribute("aria-describedby",help.id);
    row.append(help);
  }
  if(choice) for(const item of spec) control.append(new Option(item,item));
  else if(typeof initial==="boolean"){control.type="checkbox";control.setAttribute("role","switch");}
  else if(typeof initial==="number"){
    control.type=key==="delay"?"range":"number";[control.min,control.max]=spec;
    if(key==="delay"){const output=create("output");row.append(output);control.oninput=()=>output.value=control.value+" ms";}
  } else if(spec==="color") control.type="color";
  else if(spec==="model") control.setAttribute("list","models");
  else if(spec==="template") control.title="HTTPS URL with {query} in the query string";
  else if(spec==="shortcut") control.title="Enter Ctrl+letter or Ctrl+Shift+letter. A comma is also supported.";
  control.onchange=()=>{
    const value=typeof initial==="boolean"?control.checked:typeof initial==="number"?Number(control.value):control.value.trim();
    send("pref "+JSON.stringify([key,value]));

  };
  inputs.set(key,control);
}
const credentials=rowFor(groups[1],"Gemini API key (optional)");
const keyField=create("input");keyField.type="password";keyField.autocomplete="off";keyField.id="providerKey";keyField.placeholder="GEMINI_API_KEY";
credentials.firstChild.htmlFor=keyField.id;
const keyStatus=create("small");
const saveKey=action("Save key",()=>{
  if(keyField.value.trim()){send("credential "+JSON.stringify(["save",keyField.value.trim()]));keyField.value="";}
});
const removeKey=action("Remove",()=>send('credential ["remove"]'));
credentials.append(keyField,saveKey,removeKey,keyStatus);
rowFor(groups[1]).append("Codex and Antigravity use your local CLI session. A Gemini API key is only needed when routing to Gemini API.");
rowFor(groups[2]).append("Continue where you left off restores regular tabs after a normal exit. InPrivate addresses stay out of session storage.");
rowFor(groups[4]).append("Interactive site downloads are blocked in this preview. Agent download confirmation is under Agent & Automation.");
const aboutVersion = create("span");
const aboutStatus = create("span");
aboutStatus.setAttribute("role", "status");
rowFor("About Luna").append(aboutVersion, action("Check for Updates", () => send("updateCheck")));
rowFor("About Luna").append(aboutStatus);
function updateAbout(update) {
  aboutVersion.textContent = "Version " + update.version;
  aboutStatus.textContent = update.status;
}
const clearRow=rowFor(groups[3]);clearRow.dataset.keywords="history cache cookies saved passwords agent logs";
clearRow.append(action("Clear browsing data",()=>el("clearDialog").showModal()));
for(const item of ["History","Cache","Cookies","Saved passwords","Agent Logs"]){
  const label=create("label"),check=create("input");check.type="checkbox";check.value=item;label.append(check,item);el("clearChoices").append(label);
}
el("dismissClear").onclick=()=>el("clearDialog").close();
el("confirmClear").onclick=()=>{
  const selected=Array.from(el("clearChoices").querySelectorAll(":checked"),c=>c.value);
  if(selected.length){send("clear "+JSON.stringify(selected));el("clearDialog").close();}
};
function updateAgentModels(payload){
  if(!payload||!payload.provider)return;
  dynamicModels[payload.provider]=(payload.models||[]).map(m=>m.id);
  if(payload.provider===prefs.provider){
    models.replaceChildren(...dynamicModels[payload.provider].map(value=>new Option(value,value)));
  }
}
function showCredential(s){
  if(s.private){
    keyStatus.textContent="Gemini API keys are saved per persistent profile.";
    removeKey.disabled=true;
    return;
  }
  keyStatus.textContent=s.credential?"Gemini API key saved in Windows Credential Manager":"No Gemini API key configured";
  removeKey.disabled=!s.credential;
}
function updateSettings(s) {
  prefs=s.prefs;
  for (const input of credentials.querySelectorAll("input,button")) {
    input.disabled = Boolean(s.private);
  }
  inputs.get("savePasswords").disabled=Boolean(s.private);
  el("password-saving-help").textContent=s.private
    ? "Password saving is unavailable in InPrivate windows."
    : "WebView2 can save and autofill passwords for this profile. Use Clear browsing data to remove saved passwords.";
  const passwordChoice=el("clearChoices").querySelector('input[value="Saved passwords"]');
  passwordChoice.closest("label").hidden=Boolean(s.private);
  if(s.private) passwordChoice.checked=false;
  const root=document.documentElement;
  root.dataset.theme=prefs.theme;
  root.style.setProperty("--accent",prefs.accent);
  root.style.setProperty("--brand","color-mix(in srgb,var(--accent) 65%,var(--ink))");
  root.style.setProperty("--toolbar",prefs.bar?"116px":"84px");
  root.style.setProperty("--settings-size",({Small:12,Medium:14,Large:17})[prefs.font]+"px");
  el("home").hidden=!prefs.home;el("bookmarkBar").hidden=!prefs.bar;
  el("settingsPage").hidden=!s.settingsPage;
  el("query").placeholder="Search "+prefs.engine+" or enter an address";
  const snapshot=JSON.stringify(s.bookmarks);
  if(snapshot!==bookmarkSnapshot){
    el("bookmarkBar").replaceChildren(...s.bookmarks.map(url=>action(url,()=>send("go "+url))));
    if(!s.bookmarks.length)el("bookmarkBar").textContent="No session bookmarks";
    bookmarkSnapshot=snapshot;
  }
  if(!s.settingsPage){lastProvider="";keyField.value="";el("clearDialog").close();return;}
  if(lastProvider!==prefs.provider){
    lastProvider=prefs.provider;keyField.value="";
    const cached=dynamicModels[lastProvider]||[];
    models.replaceChildren(...cached.map(value=>new Option(value,value)));
    send("agent-fetch "+JSON.stringify({provider:lastProvider,force:false}));
    if (!s.private) send('credential ["status"]');
    else showCredential({private:true});
  }
  for(const [key,input] of inputs){
    if(!s.force && document.activeElement===input)continue;
    if(input.type==="checkbox")input.checked=prefs[key];
    else input.value=prefs[key];
    if(key==="delay")input.oninput();
  }
  filterSettings();
}
document.addEventListener("keydown",e=>{
  if(!e.ctrlKey || e.altKey || e.metaKey)return;
  const chord="Ctrl+"+(e.shiftKey?"Shift+":"")+e.key.toUpperCase();
  const key=["focus","new","close","sidebar","settings"].find(k=>prefs[k]===chord);
  if(key){e.preventDefault();send(key==="close"?"closeActive":key);}
});
