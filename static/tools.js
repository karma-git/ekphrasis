// Manual tools on the photo page: Cropper.js for geometry, server-rendered preview for light & colour.
(function () {
  const root = document.getElementById("tools");
  if (!root) return;
  const pid = root.dataset.pid, n = +root.dataset.n;
  const natW = +root.dataset.w, natH = +root.dataset.h;  // full-size dimensions of the base version
  const img = document.getElementById("crop-img");
  const viewer = document.getElementById("viewer");
  const state = { rotQuarter: 0, straighten: 0, flipH: false, flipV: false, aspect: NaN, adj: {} };
  let cropper = null, previewTimer = null;

  const $ = (sel) => root.querySelector(sel);
  const totalRotate = () => ((state.rotQuarter + state.straighten) % 360 + 360) % 360;

  // rotated canvas size for an image w×h rotated by deg (what Cropper's getData() coordinates are relative to)
  function bbox(w, h, deg) {
    const a = (deg * Math.PI) / 180, s = Math.abs(Math.sin(a)), c = Math.abs(Math.cos(a));
    return [w * c + h * s, w * s + h * c];
  }
  // largest axis-aligned rect inside a rotated w×h rect (no empty corners)
  function inscribed(w, h, deg) {
    const a = (deg * Math.PI) / 180, s = Math.abs(Math.sin(a)), c = Math.abs(Math.cos(a));
    const wLong = w >= h, long = wLong ? w : h, short = wLong ? h : w;
    if (short <= 2 * s * c * long || Math.abs(s - c) < 1e-10) {
      const x = 0.5 * short;
      return wLong ? [x / s, x / c] : [x / c, x / s];
    }
    const c2 = c * c - s * s;
    return [(w * c - h * s) / c2, (h * c - w * s) / c2];
  }
  // biggest rect of the given aspect inside (w, h)
  function fitAspect(w, h, aspect) {
    if (!aspect) return [w, h];
    return w / h > aspect ? [h * aspect, h] : [w, w / aspect];
  }

  function fullFrame() {
    if (!cropper) return;
    const im = cropper.getImageData(), nw = im.naturalWidth, nh = im.naturalHeight, r = totalRotate();
    const [W, H] = bbox(nw, nh, r);
    let [w, h] = r % 90 ? inscribed(nw, nh, r) : [W, H];
    [w, h] = fitAspect(w, h, state.aspect);
    cropper.setData({ x: (W - w) / 2, y: (H - h) / 2, width: w, height: h });
  }

  function cropFractions() {
    if (!cropper) return null;
    const d = cropper.getData(), im = cropper.getImageData();
    const [W, H] = bbox(im.naturalWidth, im.naturalHeight, totalRotate());
    const f = { x: d.x / W, y: d.y / H, w: d.width / W, h: d.height / H };
    if (state.aspect) f.aspect = state.aspect;
    return f;
  }

  function ops() {
    const maxSide = +$("[name=max_side]").value || null;
    return { rotate: totalRotate(), flip_h: state.flipH, flip_v: state.flipV, crop: cropFractions(),
             max_side: maxSide, adj: state.adj };
  }

  function updateInfo() {
    const c = cropFractions();
    if (!c) return;
    const [W, H] = bbox(natW, natH, totalRotate());
    let w = Math.round(c.w * W), h = c.aspect ? Math.round(w / c.aspect) : Math.round(c.h * H);
    const m = +$("[name=max_side]").value;
    if (m && Math.max(w, h) > m) { const k = m / Math.max(w, h); w = Math.round(w * k); h = Math.round(h * k); }
    $("#out-size").textContent = `${w}×${h}`;
  }

  function previewUrl() {
    return `/p/${pid}/tools/preview?n=${n}&adj=${encodeURIComponent(JSON.stringify(state.adj))}&t=${Date.now()}`;
  }

  function initCropper() {
    if (cropper) return;
    img.src = previewUrl();
    img.onload = () => {
      img.onload = null;
      cropper = new Cropper(img, {
        viewMode: 1, autoCropArea: 1, background: false, zoomOnWheel: false, toggleDragModeOnDblclick: false,
        responsive: true, restore: false,
        ready() { applyTransform(false); updateInfo(); },
        crop() { updateInfo(); },
      });
    };
  }

  function applyTransform(resetCrop = true) {
    if (!cropper) return;
    cropper.scale(state.flipH ? -1 : 1, state.flipV ? -1 : 1);
    cropper.rotateTo(totalRotate());
    cropper.setAspectRatio(state.aspect);
    if (resetCrop) fullFrame();
    $("#straighten-val").textContent = `${state.straighten.toFixed(1)}°`;
    updateInfo();
  }

  function schedulePreview() {
    clearTimeout(previewTimer);
    previewTimer = setTimeout(() => { if (cropper) cropper.replace(previewUrl(), true); }, 180);
  }

  // ----- tabs -----
  document.querySelectorAll("[data-tab]").forEach((b) =>
    b.addEventListener("click", () => {
      const tab = b.dataset.tab;
      document.querySelectorAll("[data-tab]").forEach((x) => x.classList.toggle("active", x === b));
      document.querySelectorAll("[data-pane]").forEach((p) => (p.hidden = p.dataset.pane !== tab));
      viewer.classList.toggle("editing", tab === "tools");
      if (tab === "tools") initCropper();
      document.dispatchEvent(new CustomEvent("tab", { detail: tab }));
    }));

  // ----- geometry controls -----
  root.addEventListener("click", (e) => {
    const b = e.target.closest("button[data-act]");
    if (!b) return;
    const act = b.dataset.act;
    if (act === "rot-left") state.rotQuarter = (state.rotQuarter + 270) % 360;
    if (act === "rot-right") state.rotQuarter = (state.rotQuarter + 90) % 360;
    if (act === "flip-h") state.flipH = !state.flipH;
    if (act === "flip-v") state.flipV = !state.flipV;
    if (act === "reset-geom") {
      Object.assign(state, { rotQuarter: 0, straighten: 0, flipH: false, flipV: false, aspect: NaN });
      $("[name=straighten]").value = 0;
      root.querySelectorAll("[data-aspect]").forEach((x) => x.classList.toggle("active", x.dataset.aspect === "free"));
    }
    if (act === "smart") return smartCrop(b);
    if (act === "auto") return autoAdjust(b);
    if (act === "reset-adj") { state.adj = {}; syncSliders(); return schedulePreview(); }
    if (act === "reset-all") { location.reload(); return; }
    applyTransform();
  });

  root.querySelectorAll("[data-aspect]").forEach((b) =>
    b.addEventListener("click", () => {
      root.querySelectorAll("[data-aspect]").forEach((x) => x.classList.toggle("active", x === b));
      const v = b.dataset.aspect;
      if (v === "free") state.aspect = NaN;
      else if (v === "orig") state.aspect = (state.rotQuarter % 180 ? natH / natW : natW / natH);
      else { const [a, c] = v.split(":").map(Number); state.aspect = a / c; }
      applyTransform();
    }));

  $("[name=straighten]").addEventListener("input", (e) => {
    state.straighten = +e.target.value;
    applyTransform();
  });
  $("[name=straighten]").addEventListener("dblclick", (e) => { e.target.value = 0; state.straighten = 0; applyTransform(); });
  $("[name=max_side]").addEventListener("input", updateInfo);

  async function smartCrop(btn) {
    if (!cropper) return;
    let aspect = state.aspect;
    if (!aspect) {  // free: keep the current crop box's proportions
      const d = cropper.getData();
      aspect = d.width / d.height;
    }
    btn.disabled = true;
    try {
      const body = new FormData();
      body.set("n", n); body.set("aspect", aspect);
      body.set("ops", JSON.stringify({ rotate: totalRotate(), flip_h: state.flipH, flip_v: state.flipV }));
      const r = await fetch(`/p/${pid}/tools/smartcrop`, { method: "POST", body });
      const f = await r.json();
      const im = cropper.getImageData();
      const [W, H] = bbox(im.naturalWidth, im.naturalHeight, totalRotate());
      cropper.setData({ x: f.x * W, y: f.y * H, width: f.w * W, height: f.h * H });
    } finally { btn.disabled = false; }
  }

  // ----- light & colour -----
  const sliders = root.querySelectorAll("input[data-adj]");
  function fmt(k, v) { return k === "exposure" ? `${v > 0 ? "+" : ""}${(+v).toFixed(2)}` : `${v > 0 ? "+" : ""}${Math.round(v)}`; }
  function syncSliders() {
    sliders.forEach((s) => {
      const k = s.dataset.adj, v = state.adj[k] || 0;
      s.value = v;
      s.closest(".slider").querySelector("output").textContent = fmt(k, v);
    });
  }
  sliders.forEach((s) => {
    s.addEventListener("input", () => {
      const k = s.dataset.adj, v = +s.value;
      if (v) state.adj[k] = v; else delete state.adj[k];
      s.closest(".slider").querySelector("output").textContent = fmt(k, v);
      schedulePreview();
    });
    s.addEventListener("dblclick", () => { s.value = 0; s.dispatchEvent(new Event("input")); });
  });

  async function autoAdjust(btn) {
    btn.disabled = true;
    try {
      const r = await fetch(`/p/${pid}/tools/auto?n=${n}`);
      state.adj = { ...state.adj, ...(await r.json()) };
      syncSliders();
      schedulePreview();
    } finally { btn.disabled = false; }
  }

  // ----- apply -----
  root.addEventListener("submit", (e) => {
    $("[name=ops]").value = JSON.stringify(ops());
    e.submitter && (e.submitter.disabled = true);
  });
})();
