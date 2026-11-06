// Mask painting, click-to-select people, and erase / background requests.
(function () {
  const root = document.getElementById("erase");
  if (!root) return;
  const pid = root.dataset.pid, n = +root.dataset.n;
  const viewer = document.getElementById("viewer");
  const stage = document.getElementById("mask-stage"), img = document.getElementById("mask-img");
  const cv = document.getElementById("mask-canvas"), hl = document.getElementById("people-canvas");
  const ring = document.getElementById("brush-ring");
  const ctx = cv.getContext("2d"), hctx = hl.getContext("2d");
  const MASK = "rgb(255,40,90)";
  let started = false, tool = "brush", drawing = false, last = null;
  let people = [], personCanvases = [], selected = new Set(), labelsArr = null;
  const undo = [];
  const $ = (s) => root.querySelector(s);

  function fit() {
    if (!img.naturalWidth) return;
    const vw = viewer.clientWidth, vh = viewer.clientHeight;
    const k = Math.min(vw / img.naturalWidth, vh / img.naturalHeight);
    stage.style.width = `${img.naturalWidth * k}px`;
    stage.style.height = `${img.naturalHeight * k}px`;
  }
  const scale = () => img.naturalWidth / stage.clientWidth;  // natural px per screen px

  function start() {
    if (started) return fit();
    started = true;
    fetch("/mask/warm", { method: "POST" });  // preload models while the user paints
    img.onload = () => {
      cv.width = hl.width = img.naturalWidth;
      cv.height = hl.height = img.naturalHeight;
      fit();
    };
    img.src = `/p/${pid}/tools/preview?n=${n}&adj=%7B%7D`;
    window.addEventListener("resize", fit);
  }
  document.addEventListener("tab", (e) => {
    viewer.classList.toggle("masking", e.detail === "erase");
    if (e.detail === "erase") start();
  });

  // ----- tools -----
  root.querySelectorAll("[data-tool]").forEach((b) => b.addEventListener("click", () => setTool(b.dataset.tool)));
  function setTool(t) {
    tool = t;
    root.querySelectorAll("[data-tool]").forEach((x) => x.classList.toggle("active", x.dataset.tool === t));
    stage.dataset.tool = t;
  }
  const brush = $("[name=brush]");
  brush.addEventListener("input", () => { $("#brush-val").textContent = brush.value; });

  function pos(e) {
    const r = cv.getBoundingClientRect(), k = cv.width / r.width;
    return [(e.clientX - r.left) * k, (e.clientY - r.top) * k];
  }
  function pushUndo() {
    undo.push({ data: ctx.getImageData(0, 0, cv.width, cv.height), sel: new Set(selected) });
    if (undo.length > 20) undo.shift();
  }
  function stroke(a, b) {
    ctx.globalCompositeOperation = tool === "eraser" ? "destination-out" : "source-over";
    ctx.strokeStyle = ctx.fillStyle = MASK;
    ctx.lineCap = ctx.lineJoin = "round";
    ctx.lineWidth = +brush.value * scale();
    ctx.beginPath(); ctx.moveTo(a[0], a[1]); ctx.lineTo(b[0], b[1]); ctx.stroke();
    ctx.globalCompositeOperation = "source-over";
  }

  cv.addEventListener("pointerdown", (e) => {
    if (!img.naturalWidth) return;
    const p = pos(e);
    if (tool === "pick") return pick(p);
    pushUndo();
    drawing = true; last = p; stroke(p, p);
    cv.setPointerCapture(e.pointerId);
  });
  cv.addEventListener("pointermove", (e) => {
    const r = stage.getBoundingClientRect();
    const d = +brush.value;
    ring.style.cssText = tool === "pick" ? "display:none" :
      `display:block;width:${d}px;height:${d}px;left:${e.clientX - r.left - d / 2}px;top:${e.clientY - r.top - d / 2}px`;
    if (!drawing) return;
    const p = pos(e); stroke(last, p); last = p;
  });
  const end = () => { drawing = false; };
  cv.addEventListener("pointerup", end);
  cv.addEventListener("pointercancel", end);
  cv.addEventListener("pointerleave", () => { ring.style.display = "none"; });

  function doUndo() {
    const s = undo.pop();
    if (!s) return;
    ctx.putImageData(s.data, 0, 0);
    selected = s.sel;
    drawHints();
  }
  document.addEventListener("keydown", (e) => {
    if (viewer.classList.contains("masking") && (e.ctrlKey || e.metaKey) && e.key === "z") { e.preventDefault(); doUndo(); }
  });

  // ----- people -----
  function drawHints() {
    hctx.clearRect(0, 0, hl.width, hl.height);
    people.forEach((p, i) => { if (!selected.has(p.id)) hctx.drawImage(personCanvases[i], 0, 0); });
    const total = people.length;
    $("#people-info").textContent = total
      ? `Найдено: ${total}. Выделено: ${selected.size}. Синие — не выделены; режим «👆 Люди»: клик выделяет или снимает.`
      : "";
  }
  function personCanvas(id, rgb) {
    const c = document.createElement("canvas");
    c.width = cv.width; c.height = cv.height;
    const cc = c.getContext("2d"), d = cc.createImageData(c.width, c.height);
    for (let i = 0, j = 0; i < labelsArr.length; i++, j += 4) {
      if (labelsArr[i] === id) { d.data[j] = rgb[0]; d.data[j + 1] = rgb[1]; d.data[j + 2] = rgb[2]; d.data[j + 3] = 255; }
    }
    cc.putImageData(d, 0, 0);
    return c;
  }
  let maskCanvases = [];
  function toggle(idx, on) {
    const id = people[idx].id;
    ctx.globalCompositeOperation = on ? "source-over" : "destination-out";
    ctx.drawImage(maskCanvases[idx], 0, 0);
    ctx.globalCompositeOperation = "source-over";
    on ? selected.add(id) : selected.delete(id);
  }
  function pick(p) {
    if (!labelsArr) { $("#people-info").textContent = "Сначала нажмите «👥 Найти людей»."; return; }
    const id = labelsArr[Math.floor(p[1]) * cv.width + Math.floor(p[0])];
    if (!id) return;
    pushUndo();
    toggle(people.findIndex((x) => x.id === id), !selected.has(id));
    drawHints();
  }

  async function findPeople(btn) {
    btn.disabled = true;
    const info = $("#people-info");
    info.innerHTML = '<span class="spinner inline"></span> Ищу людей… (в первый раз скачивается модель, ~170 МБ)';
    try {
      const body = new FormData(); body.set("n", n);
      const r = await fetch(`/p/${pid}/mask/people`, { method: "POST", body });
      if (!r.ok) throw new Error(await r.text());
      const res = await r.json();
      const li = new Image(); li.src = res.labels; await li.decode();
      const c = document.createElement("canvas"); c.width = cv.width; c.height = cv.height;
      const cc = c.getContext("2d"); cc.imageSmoothingEnabled = false; cc.drawImage(li, 0, 0, c.width, c.height);
      const raw = cc.getImageData(0, 0, c.width, c.height).data;
      labelsArr = new Uint8Array(c.width * c.height);
      for (let i = 0; i < labelsArr.length; i++) labelsArr[i] = raw[i * 4];
      people = res.people;
      personCanvases = people.map((p) => personCanvas(p.id, [60, 140, 255]));
      maskCanvases = people.map((p) => personCanvas(p.id, [255, 40, 90]));
      pushUndo();
      selected = new Set();
      // background people: everyone except the largest (most likely the main subject)
      people.forEach((p, i) => { if (i > 0) toggle(i, true); });
      setTool("pick");
      drawHints();
      if (!people.length) info.textContent = "Людей не найдено. Закрасьте лишнее кистью.";
      else if (people.length === 1) info.textContent += " Найден один человек; он считается главным и не выделен.";
      else info.textContent += " Самый крупный считается главным и оставлен.";
    } catch (err) {
      info.textContent = `Ошибка: ${err.message}`;
    } finally { btn.disabled = false; }
  }

  // ----- actions -----
  root.addEventListener("click", (e) => {
    const b = e.target.closest("button[data-act]");
    if (!b) return;
    if (b.dataset.act === "people") findPeople(b);
    if (b.dataset.act === "undo") doUndo();
    if (b.dataset.act === "clear") { pushUndo(); ctx.clearRect(0, 0, cv.width, cv.height); selected.clear(); drawHints(); }
    if (b.dataset.act === "erase") erase(b);
  });

  async function erase(btn) {
    const px = ctx.getImageData(0, 0, cv.width, cv.height).data;
    let any = false;
    for (let i = 3; i < px.length; i += 16) if (px[i]) { any = true; break; }
    if (!any) { $("#people-info").textContent = "Маска пустая: закрасьте кистью или найдите людей."; return; }
    btn.disabled = true;
    const blob = await new Promise((r) => cv.toBlob(r, "image/png"));
    const body = new FormData();
    body.set("n", n);
    body.set("engine", root.querySelector("[name=engine]:checked").value);
    body.set("hint", $("[name=hint]").value);
    body.set("people", selected.size);
    body.set("mask", blob, "mask.png");
    // people the user kept are protected from the (server-side dilated) mask
    const kept = people.map((p, i) => (selected.has(p.id) ? null : maskCanvases[i])).filter(Boolean);
    if (kept.length) {
      const k = document.createElement("canvas"); k.width = cv.width; k.height = cv.height;
      const kc = k.getContext("2d");
      kept.forEach((c) => kc.drawImage(c, 0, 0));
      kc.globalCompositeOperation = "destination-out";
      kc.drawImage(cv, 0, 0);  // but not where the user explicitly painted
      body.set("keep", await new Promise((r) => k.toBlob(r, "image/png")), "keep.png");
    }
    const r = await fetch(`/p/${pid}/mask/erase`, { method: "POST", body });
    const status = document.getElementById("status");
    status.innerHTML = r.ok ? await r.text() : `<div class="job error">✖ ${await r.text()}</div>`;
    if (window.htmx) htmx.process(status);
    document.querySelector("[data-tab=codex]").click();
    btn.disabled = false;
  }
})();
