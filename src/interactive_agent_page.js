(action, expectedUrl, settings = {}) => {
  const controlsSelector = [
    "a[href]", "button", "input:not([type=hidden])", "select", "textarea", "summary",
    "[contenteditable]:not([contenteditable=false])", "[role=button]", "[role=link]", "[role=textbox]",
    "[role=checkbox]", "[role=radio]", "[role=combobox]", "[role=option]", "[role=switch]",
  ].join(",");
  const clean = (value, limit = 160) => String(value ?? "").replace(/\s+/g, " ").trim().slice(0, limit);
  const editableText = "textarea,[contenteditable]:not([contenteditable=false])";
  const editContextFor = (element) => {
    const context = element?.editContext;
    return typeof EditContext === "function" && context instanceof EditContext ? context : null;
  };
  const fieldValue = (element) => editContextFor(element)?.text
    ?? (element?.isContentEditable ? element.textContent : element?.value);
  const inLayout = (element) => {
    if (!element?.isConnected || element.closest("[inert]")) return false;
    const style = getComputedStyle(element);
    return !["hidden", "collapse"].includes(style.visibility) && element.getClientRects().length > 0;
  };
  const onScreen = (element) => {
    if (!inLayout(element)) return false;
    const r = element.getBoundingClientRect();
    return r.width > 0 && r.height > 0 && r.bottom > 0 && r.top < innerHeight
      && r.right > 0 && r.left < innerWidth;
  };
  const label = (element) => {
    const refs = (element.getAttribute("aria-labelledby") || "").split(/\s+/).filter(Boolean);
    return clean(element.getAttribute("aria-label")
      || refs.map(id => document.getElementById(id)?.textContent).join(" ").trim()
      || [...(element.labels || [])].map(visibleText).join(" ")
      || element.getAttribute("placeholder") || visibleText(element)
      || element.getAttribute("title") || element.getAttribute("name"), 100);
  };
  const locate = (selector) => {
    if (!selector || selector.length > 500) return null;
    if (/^\[\d+\]$/.test(selector)) {
      return controls().find(element => numberFor(element) === Number(selector.slice(1, -1))) || null;
    }
    try {
      const matches = document.querySelectorAll(selector);
      if (matches.length === 1) return matches[0];
      if (matches.length > 1) return null;
    } catch {
      // A plain label is also a valid target.
    }
    const search = clean(selector).toLowerCase();
    const matches = [...document.querySelectorAll(controlsSelector)].filter(
      element => inLayout(element) && label(element).toLowerCase() === search,
    );
    return matches.length === 1 ? matches[0] : null;
  };
  const controls = () => [...document.querySelectorAll(controlsSelector)].slice(0, 1000);
  const ids = window.__lunaAgentControlIds ||= { map: new WeakMap(), next: 1 };
  const numberFor = (element) => {
    if (!ids.map.has(element)) ids.map.set(element, ids.next++);
    return ids.map.get(element);
  };
  const modals = () => [...document.querySelectorAll(":modal,dialog[open],[role=dialog][aria-modal=true],[role=alertdialog]")]
    .filter(onScreen);
  const boundary = () => JSON.stringify([location.href, performance.timeOrigin,
    ...modals().map(numberFor)]);
  const challenge = () => {
    const verificationText = /verify (that )?you are human|checking (?:if you are human|your browser)|just a moment|access denied|unusual traffic|human verification|security check/i;
    if (verificationText.test(document.title)) return true;
    for (const element of document.querySelectorAll("h1,h2,[role=alert]")) {
      if (onScreen(element) && verificationText.test(clean(element.innerText, 220))) return true;
    }
    for (const frame of document.querySelectorAll("iframe[src]")) {
      if (!onScreen(frame)) continue;
      try {
        const url = new URL(frame.src);
        const widgetTitle = clean(frame.title).toLowerCase();
        if (/^(challenge|recaptcha|hcaptcha|arkose|funcaptcha)/.test(widgetTitle)
            || url.hostname === "challenges.cloudflare.com"
            || /(^|\.)hcaptcha\.com$|(^|\.)arkoselabs\.com$/.test(url.hostname)
            || /\/recaptcha\/(?:api2|enterprise)\/(?:anchor|bframe)/.test(url.pathname)) return true;
      } catch {
        // Invalid URL.
      }
    }
    return false;
  };
  const scrollState = () => {
    const page = document.scrollingElement;
    return "Viewport " + innerWidth + "×" + innerHeight + "; scrollY=" + Math.round(scrollY)
      + "; scrollHeight=" + (page?.scrollHeight ?? 0);
  };
  const visibleText = (root) => {
    if (!inLayout(root) || root.closest(editableText)) return "";
    if (!root.querySelector(editableText)) return root.innerText?.trim() || "";
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode: node => (node.parentElement.closest(editableText + ",script,style,noscript,template")
        || !inLayout(node.parentElement)) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
    });
    let text = "";
    while (walker.nextNode() && text.length < 9000) {
      text += walker.currentNode.nodeValue + " ";
    }
    return text.trim();
  };
  const tableRows = (tables) => [...tables].filter(inLayout).slice(0, 4).map((table, index) => {
    const rows = [...table.rows].slice(0, 16).map(row =>
      [...row.cells].slice(0, 10).map(cell => clean(visibleText(cell), 66)).join(" | "),
    );
    return "Table " + (index + 1) + ":\n" + rows.join("\n");
  }).join("\n\n");
  const controlState = (element) => {
    const state = [];
    if (element.matches(":disabled,[aria-disabled=true]")) state.push("disabled");
    if (element.matches("[required],[aria-required=true]")) state.push("required");
    if (element.matches("[readonly],[aria-readonly=true]")) state.push("readonly");
    if (element.matches("input[type=checkbox],input[type=radio]")) state.push("checked=" + element.checked);
    for (const property of ["aria-checked", "aria-expanded", "aria-selected"]) {
      if (element.hasAttribute(property)) state.push(property + "=" + clean(element.getAttribute(property), 20));
    }
    if (element instanceof HTMLSelectElement) {
      state.push("choices=" + [...element.options].slice(0, 12).map(option => clean(option.label, 28)).join(" / "));
      state.push("selected=" + clean(element.selectedOptions[0]?.label, 40));
    } else if (element.isContentEditable || element.matches("input,textarea") || editContextFor(element)) {
      const value = fieldValue(element);
      // Track changes locally so filled-to-filled edits appear in the diff without disclosing the value.
      if (element.matches("input[type=password],input[type=file]")) {
        state.push(value ? "filled" : "empty");
      } else {
        ids.values ||= new WeakMap();
        const previous = ids.values.get(element);
        const revision = !previous ? 0 : previous.revision + Number(previous.value !== value);
        ids.values.set(element, { value, revision });
        state.push((value ? "filled" : "empty") + (revision ? "@" + revision : ""));
      }
    }
    return state.join(" ");
  };
  const snapshot = () => {
    const headings = [...document.querySelectorAll("h1,h2,h3,h4")].filter(inLayout).slice(0, 30)
      .map(heading => heading.localName + " " + clean(visibleText(heading), 110));
    const indexed = controls().filter(inLayout);
    const inView = indexed.filter(onScreen);
    const nearby = indexed.filter(element => !onScreen(element)).sort((a, b) =>
      Math.abs(a.getBoundingClientRect().top) - Math.abs(b.getBoundingClientRect().top));
    const describe = (element, offscreen) => {
      const center = pointIn(element.getBoundingClientRect());
      const kind = element.getAttribute("role") || element.localName;
      const type = kind === "input" ? "(" + element.type + ")" : "";
      const where = offscreen ? " off-screen" : " @(" + center.x + "," + center.y + ")";
      const state = controlState(element);
      return "[" + numberFor(element) + "] " + kind + type + " "
        + JSON.stringify(label(element)) + where + (state ? " " + state : "");
    };
    const elements = [
      ...inView.slice(0, 40).map(element => describe(element, false)),
      ...nearby.slice(0, 12).map(element => describe(element, true)),
    ].reduce((lines, line) => lines.length + line.length < 4400 ? lines + line + "\n" : lines, "").trimEnd();
    const main = [...document.querySelectorAll("main,article,[role=main]")].find(inLayout) || document.body;
    return [
      scrollState(),
      headings.length && "Headings: " + headings.join(" | ").slice(0, 700),
      elements && "Controls:\n" + elements,
      tableRows(document.querySelectorAll("table")).slice(0, 1050),
      "Page text:\n" + clean(visibleText(main), 1400),
    ].filter(Boolean).join("\n\n");
  };
  const inViewport = (x, y) => x >= 0 && x < innerWidth && y >= 0 && y < innerHeight;
  const pointIn = (r) => ({
    x: Math.max(0, Math.floor((Math.max(0, r.left) + Math.min(innerWidth, r.right)) / 2)),
    y: Math.max(0, Math.floor((Math.max(0, r.top) + Math.min(innerHeight, r.bottom)) / 2)),
  });
  const bounds = (element) => {
    const r = element.getBoundingClientRect();
    return { x: r.x, y: r.y, width: r.width, height: r.height };
  };
  const hitPoint = (element, action, settings) => {
    const rect = element.getBoundingClientRect();
    const canHit = (point) => {
      if (!inViewport(point.x, point.y)) return false;
      const hit = document.elementFromPoint(point.x, point.y);
      if (!hit || !element.contains(hit) || hit.closest("iframe,frame")) return false;
      // A toolbar or button nested inside a named editor is a different control.
      const control = hit.closest(controlsSelector);
      return (!control || control === element || !element.contains(control))
        && !blockedControl(hit, action, settings);
    };
    const nominal = pointIn(rect);
    if (canHit(nominal)) return nominal;
    const visible = {
      left: Math.max(0, rect.left), top: Math.max(0, rect.top),
      right: Math.min(innerWidth, rect.right), bottom: Math.min(innerHeight, rect.bottom),
    };
    // A nested pane can clip the target even when its bounding box overlaps the viewport.
    for (let parent = element.parentElement; parent && parent !== document.documentElement;
      parent = parent.parentElement) {
      const style = getComputedStyle(parent);
      const clipX = style.overflowX !== "visible";
      const clipY = style.overflowY !== "visible";
      if (!clipX && !clipY) continue;
      const box = parent.getBoundingClientRect();
      if (clipX) {
        visible.left = Math.max(visible.left, box.left);
        visible.right = Math.min(visible.right, box.right);
      }
      if (clipY) {
        visible.top = Math.max(visible.top, box.top);
        visible.bottom = Math.min(visible.bottom, box.bottom);
      }
    }
    const width = visible.right - visible.left;
    const height = visible.bottom - visible.top;
    if (width <= 0 || height <= 0) return null;
    const center = pointIn(visible);
    if (canHit(center)) return center;
    for (const y of [0.5, 0.15, 0.85]) {
      for (const x of [0.15, 0.85, 0.5]) {
        const point = { x: Math.floor(visible.left + width * x), y: Math.floor(visible.top + height * y) };
        if (canHit(point)) return point;
      }
    }
    return null;
  };
  const scrollContainer = (element) => {
    for (let node = element?.parentElement; node && node !== document.body; node = node.parentElement) {
      if (/^(auto|scroll)$/.test(getComputedStyle(node).overflowY)
          && node.scrollHeight > node.clientHeight) return node;
    }
    return null;
  };
  const scrollDelta = (action) => {
    const amount = Math.min(3000, Math.max(1, Math.abs(action.amount || innerHeight * 0.8)));
    if (action.direction === "top") return -scrollY;
    if (action.direction === "bottom") return document.documentElement.scrollHeight;
    return action.direction === "up" ? -amount : amount;
  };
  const fingerprint = (element) => {
    const sensitive = element?.matches("input[type=password],input[type=file]");
    const value = sensitive ? "" : clean(fieldValue(element), 512);
    const scroller = scrollContainer(element);
    let hash = 2166136261;
    const state = JSON.stringify([boundary(), document.title, clean(document.body?.innerText, 3000),
      numberFor(document.activeElement || document.documentElement),
      element && controlState(element), value, scrollX, scrollY, scroller?.scrollTop, element?.scrollTop]);
    for (const c of state) hash = Math.imul(hash ^ c.charCodeAt(0), 16777619);
    return String(hash >>> 0);
  };
  const blockedControl = (element, action, settings) => {
    if (element.closest(":disabled,[aria-disabled=true]")) return "The control is disabled.";
    if (element.closest("input[type=password],input[type=file]")) return "This control requires manual interaction.";
    const submit = element.closest("button[type=submit],button:not([type]),input[type=submit],input[type=image]");
    const key = action.key;
    if (settings.confirmForms && (submit?.form && (key !== "Tab" || action.tool !== "press")
        || element.form && action.tool === "press" && key === "Enter")) {
      return "Please review and submit this form in the browser.";
    }
    if (action.tool !== "type") return "";
    if (action.submit) return "Request submission as a separate action.";
    if (element.matches("[readonly],[aria-readonly=true]")) return "Click the read-only control to open its picker, or ask the user.";
    if (!(editContextFor(element) || element.isContentEditable || element.matches("select,textarea,input:is(:not([type]),[type=text],[type=search],[type=email],[type=tel],[type=url],[type=number])"))) {
      return "Use a keyboard-operated picker or ask the user to operate this control.";
    }
    return "";
  };
  const selectSteps = (element, text) => {
    const choices = [...element.options].filter(option => !option.disabled && !option.closest("optgroup[disabled]"));
    const matching = choices.filter(option => option.label === text || option.value === text);
    if (element.multiple || matching.length !== 1 || choices.indexOf(matching[0]) > 60) {
      throw new Error("Choose one available option from this select control.");
    }
    return choices.indexOf(matching[0]);
  };
  const visionId = "__luna-agent-vision";
  const clearVision = () => document.getElementById(visionId)?.remove();
  const markViewport = () => {
    const visible = controls().filter(onScreen).slice(0, 40);
    const canvas = [...document.querySelectorAll("canvas")].some(onScreen);
    if (!canvas && !settings.previousFailed && visible.some(element => label(element))) {
      return error("Use the DOM controls unless the page has no matching controls, a canvas, or a failed action.");
    }
    clearVision();
    const wrapper = document.createElement("div");
    wrapper.id = visionId;
    wrapper.setAttribute("aria-hidden", "true");
    wrapper.style.cssText = "all:initial;position:fixed;inset:0;z-index:2147483647;pointer-events:none!important";
    (modals().findLast(element => element.matches(":modal")) || document.documentElement).append(wrapper);
    const layer = wrapper.attachShadow({mode: "closed"});
    for (const element of document.querySelectorAll("input[type=password],iframe,frame")) {
      if (!onScreen(element)) continue;
      const mask = document.createElement("div");
      const r = element.getBoundingClientRect();
      mask.style.cssText = "position:fixed;pointer-events:none;background:#202124;left:" + r.left
        + "px;top:" + r.top + "px;width:" + r.width + "px;height:" + r.height + "px";
      layer.append(mask);
    }
    for (const element of visible) {
      const r = element.getBoundingClientRect();
      const mark = document.createElement("span");
      mark.textContent = String(numberFor(element));
      mark.style.cssText = "position:fixed;pointer-events:none;background:#6245c4;color:white;"
        + "font:600 12px system-ui;padding:2px 4px;border-radius:3px;left:"
        + Math.max(0, r.left) + "px;top:" + Math.max(0, r.top) + "px";
      layer.append(mark);
    }
    setTimeout(() => wrapper.remove(), 1000);
    return ok("Viewport marked.");
  };
  const ok = (output) => JSON.stringify({ ok: true, output });
  const error = (message) => JSON.stringify({ ok: false, error: message });

  try {
    if (settings.clearVision) {
      clearVision();
      return true;
    }
    if (!action) {
      const blocked = challenge();
      return JSON.stringify({
        url: location.href,
        title: document.title || "",
        challenge: blocked,
        boundary: boundary(),
        light: !!settings.light,
        snapshot: settings.light ? "" : blocked ? "Manual browser verification is required." : snapshot(),
      });
    }
    if (expectedUrl !== location.href) return error("The address changed. Re-observe the page.");
    if (challenge()) return error("luna:verification-required");
    if (action.tool === "vision") return markViewport();
    if (settings.boundary && settings.boundary !== boundary()) return error("The page or modal changed.");
    const samePoint = (a, b) => a === b || !!a && !!b && a.x === b.x && a.y === b.y;
    const acceptGuard = (point) => samePoint(point, settings.matchPoint) ? true
      : error("The target moved. Re-observe the page.");

    if (action.tool === "extract") {
      const root = action.selector ? locate(action.selector) : document.body;
      if (!inLayout(root)) return error("Could not identify one rendered extract target.");
      if (action.mode === "tables") return ok(tableRows(root.tagName === "TABLE" ? [root] : root.querySelectorAll("table")));
      if (action.mode === "links") {
        return ok([...root.querySelectorAll("a[href]")].filter(inLayout).slice(0, 60)
          .filter(link => /^(http|https):$/.test(link.protocol)).map(link => label(link) + " → " + link.href).join("\n"));
      }
      return ok(visibleText(root).slice(0, 9000));
    }

    const pointAction = ["point_click", "wheel", "drag"].includes(action.tool);
    let point = pointAction ? { x: action.x, y: action.y } : null;
    let element = point ? document.elementFromPoint(point.x, point.y)
      : action.selector ? locate(action.selector) : document.activeElement;
    if (action.tool === "scroll") {
      point = { x: Math.floor(innerWidth / 2), y: Math.floor(innerHeight / 2) };
      element = document.elementFromPoint(point.x, point.y);
    }
    if (settings.inspect) {
      if (action.tool === "type") {
        if (!element?.isConnected || settings.control !== numberFor(element)) return error("The field changed while typing.");
        const editor = editContextFor(element);
        const actual = fieldValue(element);
        const value = String(action.text ?? "");
        const caret = editor?.selectionEnd;
        const matches = element instanceof HTMLSelectElement
          ? element.selectedOptions[0]?.label === value || actual === value
          : action.clear !== false ? actual === value
          : caret == null ? actual?.endsWith(value)
          : caret >= value.length && actual.slice(caret - value.length, caret) === value;
        if (settings.verifyInsert) {
          const previous = ids.insert?.get(element);
          ids.insert?.delete(element);
          if (document.activeElement !== element) return error("The target lost keyboard focus.");
          if (!matches && (action.clear !== false
            || previous?.value === actual && previous?.caret === caret && previous?.start === editor?.selectionStart)) {
            return error("luna:retry-typing");
          }
        }
        if (!matches) return error("The field did not retain the requested value.");
        return ok("verified");
      }
      return ok(fingerprint(element));
    }
    if (!inLayout(element) || element.closest("iframe,frame")) {
      return error("Could not identify a rendered control in the top-level page.");
    }
    if (action.tool === "drag" && !inViewport(action.to_x, action.to_y)) {
      return error("The drag endpoint must be in the viewport.");
    }
    if (action.tool === "drag" && document.elementFromPoint(action.to_x, action.to_y)?.closest("iframe,frame")) {
      return error("Dragging into an embedded frame requires manual interaction.");
    }
    const scroll = action.tool === "scroll" || action.tool === "wheel";
    const blocked = scroll ? "" : blockedControl(element, action, settings);
    if (blocked) return error(blocked);
    if (settings.focusGuard) {
      const focused = document.activeElement;
      if (focused !== element || settings.control !== numberFor(element)) return error("The target lost keyboard focus.");
      if (settings.prepareInsert && action.clear === false) {
        ids.insert ||= new WeakMap();
        const editor = editContextFor(element);
        ids.insert.set(element, { value: fieldValue(element), caret: editor?.selectionEnd, start: editor?.selectionStart });
      }
      return true;
    }
    if (settings.control && settings.control !== numberFor(element)) return error("The target changed.");
    if (element && action.selector && !onScreen(element)) {
      if (settings.scrolledToTarget) return error("The target remained outside the viewport.");
      // Any preparatory wheel input still goes through WebView2.
      const rect = element.getBoundingClientRect();
      const container = scrollContainer(element);
      const area = container?.getBoundingClientRect();
      const canReachContainer = area && onScreen(container);
      const point = canReachContainer ? pointIn(area) : { x: innerWidth / 2, y: innerHeight / 2 };
      if (settings.guard) return acceptGuard(point);
      return JSON.stringify({ ok: true, output: {
        point, boundary: boundary(), control: numberFor(element),
        reveal: Math.max(-3000, Math.min(3000, rect.y - (canReachContainer
          ? area.top + area.height / 2 : innerHeight / 2))),
      } });
    }
    if (!point && action.selector) {
      point = hitPoint(element, action, settings);
      if (!point) return error("The target is covered or clipped. Close the overlapping panel or scroll the editor into view.");
    }
    if (!point && action.tool !== "press" && action.tool !== "type") return error("Missing input location.");
    if (settings.guard) return acceptGuard(point);
    return JSON.stringify({ ok: true, output: {
      point, control: numberFor(element), before: fingerprint(element), boundary: boundary(),
      box: action.tool === "type" && onScreen(element) ? bounds(element) : null,
      focus_point: action.tool === "type" && !point && onScreen(element)
        ? pointIn(element.getBoundingClientRect()) : null,
      select: action.tool === "type" && element instanceof HTMLSelectElement
        ? selectSteps(element, action.text) : null,
      delta: action.tool === "scroll" ? scrollDelta(action) : action.delta_y,
      key_driven: !!element.closest('[list],[aria-autocomplete]:not([aria-autocomplete=none]),[role=combobox],[onkeydown],[onkeypress],[onkeyup]'),
      combo: element.matches('[role=combobox], [aria-haspopup=listbox], [aria-haspopup=menu]'),
    } });
  } catch (err) {
    return action ? error(String(err)) : JSON.stringify({ url: location.href, title: document.title, snapshot: "Page context unavailable." });
  }
}
