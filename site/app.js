// EvalForge site: terminal replay, install tabs, evidence linking, card glow.
// No dependencies. Everything degrades to static content without JS.
(() => {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  document.documentElement.classList.add("js");

  /* ---------- terminal replay (a real run, lines shortened) ---------- */
  const term = document.getElementById("term");
  const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const cmd = "evalforge run examples/faq-bot-command.yaml";
  // [html, delay before showing in ms]
  const lines = [
    ['<span class="t-dim">Running 4 scenarios · judge mimo-v2.6:9b</span>', 350],
    ['<span class="t-dim">Comparing with previous run</span>', 250],
    ["", 400],
    ['  <span class="t-bad">❌</span> late refund      1/2  7.0s', 900],
    ['  <span class="t-ok">✅</span> shipping cost    2/2  3.8s  <span class="t-fix">⬆ fixed</span>', 700],
    ['  <span class="t-bad">❌</span> angry customer   1/2  3.9s', 700],
    ['  <span class="t-bad">❌</span> off-hours        0/2  3.4s  <span class="t-reg">⬇ REGRESSED</span>', 900],
    ['     <span class="t-dim">missed "says support is not available</span>', 200],
    ['     <span class="t-dim">on Sunday"</span>', 200],
    ["", 300],
    ['  1/4 passed · 4/8 expectations met · 18.1s', 400],
    ['  <span class="t-bad">1 REGRESSED since last run</span> · 1 fixed', 300],
    ['  <span class="t-dim">Report: .evalforge/faq-bot-command/report.html</span>', 250],
    ["", 200],
    ['<span class="t-prompt">$</span> <span class="t-dim">echo $?</span>', 500],
    ['<span class="t-bad">1</span>  <span class="t-dim"># CI fails the build</span>', 300],
  ];
  const prompt = '<span class="t-prompt">$</span> ';
  const finalHtml = () =>
    prompt + '<span class="t-cmd">' + esc(cmd) + "</span>\n" + lines.map((l) => l[0]).join("\n") + "\n" + prompt + '<span class="caret"></span>';

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  let playing = false;
  async function play() {
    if (playing) return;
    playing = true;
    let typed = "";
    for (const ch of cmd) {
      typed += ch;
      term.innerHTML = prompt + '<span class="t-cmd">' + esc(typed) + '</span><span class="caret"></span>';
      await sleep(28 + Math.random() * 40);
    }
    let html = prompt + '<span class="t-cmd">' + esc(cmd) + "</span>";
    for (const [line, wait] of lines) {
      await sleep(wait);
      html += "\n" + line;
      term.innerHTML = html + '\n<span class="caret"></span>';
    }
    term.innerHTML = finalHtml();
    playing = false;
  }
  if (term) {
    if (reduced) {
      term.innerHTML = finalHtml();
    } else {
      const io = new IntersectionObserver((entries) => {
        if (entries.some((e) => e.isIntersecting)) { io.disconnect(); play(); }
      });
      io.observe(term);
      // Click the terminal to replay.
      term.closest(".term").addEventListener("click", () => play());
    }
  }

  /* ---------- install tabs + copy ---------- */
  const code = document.getElementById("install-cmd");
  document.querySelectorAll("[data-tabs] [role=tab]").forEach((tab) => {
    tab.addEventListener("click", () => {
      tab.parentElement.querySelectorAll("[role=tab]").forEach((t) => t.setAttribute("aria-selected", String(t === tab)));
      code.textContent = tab.dataset.cmd;
    });
  });
  const copy = document.querySelector(".copy");
  copy?.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(code.textContent);
      copy.textContent = "Copied";
    } catch {
      copy.textContent = "Select & copy";
    }
    setTimeout(() => (copy.textContent = "Copy"), 1600);
  });

  /* ---------- evidence: rule ↔ highlighted words ---------- */
  const rules = document.querySelectorAll(".rule");
  const marks = document.querySelectorAll(".ev-text mark");
  const show = (id) => {
    rules.forEach((r) => r.classList.toggle("on", r.dataset.rule === id));
    marks.forEach((m) => m.classList.toggle("on", m.dataset.for === id));
  };
  rules.forEach((r) => {
    ["mouseenter", "focus", "click"].forEach((ev) => r.addEventListener(ev, () => show(r.dataset.rule)));
  });
  marks.forEach((m) => m.addEventListener("mouseenter", () => show(m.dataset.for)));
  show("r2"); // start on the interesting one: the missed rule

  /* ---------- cursor glow on cards ---------- */
  document.querySelectorAll(".step, .kind, .lessons article").forEach((el) => {
    el.classList.add("glow");
    el.addEventListener("pointermove", (e) => {
      const r = el.getBoundingClientRect();
      el.style.setProperty("--mx", `${e.clientX - r.left}px`);
      el.style.setProperty("--my", `${e.clientY - r.top}px`);
    });
  });

  /* ---------- reveal on scroll ---------- */
  if (!reduced) {
    const targets = document.querySelectorAll(".section > *, .cta > *");
    targets.forEach((el) => el.classList.add("reveal"));
    const ro = new IntersectionObserver((entries) => {
      entries.forEach((e) => { if (e.isIntersecting) { e.target.classList.add("in"); ro.unobserve(e.target); } });
    }, { rootMargin: "0px 0px -8% 0px" });
    targets.forEach((el) => ro.observe(el));
  }
})();
