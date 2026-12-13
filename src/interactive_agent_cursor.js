((command, p, box) => {
  const id = "__luna-agent-pointer";
  let host = document.getElementById(id);
  if (command === "hide") { host?.remove(); return true; }
  const layer = [...document.querySelectorAll(":modal")].at(-1) || document.documentElement;
  if (!host) {
    host = document.createElement("div");
    host.id = id;
    host.setAttribute("aria-hidden", "true");
    host.style.cssText = "all:initial;position:fixed;inset:0;z-index:2147483647;pointer-events:none!important";
    layer.append(host);
    const shadow = host.attachShadow({ mode: "open" });
    shadow.innerHTML = `
      <style>
        * { pointer-events: none !important; }
        #pointer {
          position: fixed;
          left: 0;
          top: 0;
          filter: drop-shadow(0 0 5px #8568ed);
          transition: transform 60ms cubic-bezier(.25, .7, .25, 1);
        }
        span {
          position: absolute;
          top: 15px;
          left: 13px;
          color: white;
          background: #6245c4;
          border-radius: 10px;
          padding: 2px 6px;
          font: 600 11px system-ui, sans-serif;
        }
        .ring, .ripple {
          position: fixed;
          box-sizing: border-box;
          border: 2px solid #967bf1;
        }
        .ring { border-radius: 5px; }
        .ripple {
          width: 20px;
          height: 20px;
          margin: -10px;
          border-radius: 50%;
          animation: pop 420ms ease-out forwards;
        }
        @keyframes pop {
          from { transform: scale(.5); opacity: 1; }
          to { transform: scale(2.2); opacity: 0; }
        }
        @media (prefers-reduced-motion: reduce) {
          #pointer { transition: none; }
          .ripple { animation: none; }
        }
      </style>
      <div id="pointer">
        <svg viewBox="0 0 20 22" width="18" height="20">
          <path d="M1 1L2 19L7 14L11 21L14 19L10 12L18 11Z" fill="#795be0" stroke="white"/>
        </svg>
        <span>Agent</span>
      </div>`;
    const pointer = shadow.getElementById("pointer");
    pointer.style.transition = "none";
    pointer.style.transform = "translate(" + p.startX + "px," + p.startY + "px)";
    void pointer.offsetWidth;
    pointer.style.transition = "";
  }
  if (host.parentElement !== layer) layer.append(host);
  const shadow = host.shadowRoot;
  shadow.getElementById("pointer").style.transform = "translate(" + p.x + "px," + p.y + "px)";
  shadow.querySelector(".ring")?.remove();
  const mark = (kind, x, y) => {
    const element = document.createElement("div");
    element.className = kind;
    element.style.left = x + "px";
    element.style.top = y + "px";
    shadow.append(element);
    return element;
  };
  if (command === "click") {
    const ripple = mark("ripple", p.x, p.y);
    setTimeout(() => ripple.remove(), 450);
  }
  if (box) {
    const ring = mark("ring", box.x, box.y);
    ring.style.width = box.width + "px";
    ring.style.height = box.height + "px";
  }
  return true;
})
