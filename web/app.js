import {
  mountAppShell,
  mountNavigation,
  createViewMenu,
  setButtonIcon,
  createAppNavigation,
  adaptDisclosure,
  createImageLoader,
  setButtonBusy,
  dismissOnBackdrop,
  setNotice,
  homeAssistantReviewHost,
} from "./app-kit.js?v=__HA_KIT_ASSET_ID__";
import {
  groupClips,
  guide,
  highlights,
  stateAt,
  departure,
  incidents,
  parcels,
  findEvents,
  recordingTrail,
  solarTime,
  overnight,
  visibleWildlife,
  fullReel,
  fastRefresh,
  walkOptions,
  localDay,
} from "./timeline.js?v=__HA_APP_ASSET_ID__";

const $ = (id) => document.getElementById(id);
const content = $("content"),
  dialog = document.querySelector("dialog"),
  movie = $("movie");
const loader = createImageLoader();
const tabs = {
  wildlife: { label: "Wildlife", title: "Wildlife TV" },
  rewind: { label: "Rewind", title: "House Rewind" },
  parcels: { label: "Parcels", title: "Package Detective" },
  guide: { label: "Guide", title: "Field guide" },
  day: { label: "Today", title: "Today" },
};
let data,
  encounters = [],
  cameraById = new Map(),
  active = "wildlife",
  navigation;
let showVisitFilters = false,
  showEventFilters = false;
let featuredId = null;
let pageLimit = 24,
  wildlifePeriod = "all",
  speciesFilter = "",
  period = "day",
  search = "",
  typeFilter = "";
let chosenDate = "",
  scrub = null,
  lastFocus,
  playlist = [],
  current = 0,
  inFlight = false,
  refreshing = false;
let revision = 0,
  loadedAt = 0,
  weatherExpiry,
  reviewsChanged = false,
  liveOpen = false,
  follow = true,
  liveCamera = "",
  liveTimer,
  pendingLive;

function el(tag, className = "", ...parts) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...parts.filter((x) => x != null));
  return node;
}
function button(label, fn, cls = "quiet") {
  const b = el("button", cls, label);
  b.type = "button";
  b.addEventListener("click", (ev) => fn(ev.currentTarget));
  return b;
}
function control(label, input) {
  return el("label", "control", label, input);
}
function choices(options, selected, fn) {
  const list = el("select");
  for (const [value, label] of options)
    list.append(new Option(label, value, false, value === selected));
  list.onchange = () => fn(list.value);
  return list;
}
function short(text) {
  return el("span", "meta", text);
}
function paragraph(text) {
  return el("p", "meta", text);
}
function notice(text) {
  return el("p", "empty", text);
}
function title(text, summary) {
  return el(
    "div",
    "intro",
    el("h1", embedded ? "kit-visually-hidden" : "", text),
    summary ? paragraph(summary) : null,
  );
}
function sectionTitle(text, tail) {
  return el("div", "section-heading", el("h2", "", text), tail);
}
function count(n, name) {
  return n + " " + name + (n === 1 ? "" : "s");
}
function cap(s) {
  return s ? s.charAt(0).toUpperCase() + s.slice(1) : "Unidentified";
}
function cam(id) {
  return cameraById.get(id)?.name || "Camera";
}
function duration(s) {
  return s >= 3600
    ? Math.floor(s / 3600) + "h " + Math.floor((s % 3600) / 60) + "m"
    : s >= 60
      ? Math.floor(s / 60) + "m " + (s % 60) + "s"
      : s + "s";
}
function format(at, options) {
  return new Intl.DateTimeFormat("en-US", {
    ...options,
    timeZone: data.timezone,
  }).format(at * 1000);
}
function clock(at, seconds = false) {
  return format(at, {
    hour: "numeric",
    minute: "2-digit",
    ...(seconds ? { second: "2-digit" } : {}),
  });
}
function day(at, year = false) {
  return format(at, {
    month: "short",
    day: "numeric",
    ...(year ? { year: "numeric" } : {}),
  });
}
function date(at) {
  return day(at) + " · " + clock(at);
}
function label(clip) {
  return (
    clip.correction ||
    (clip.label
      ? "Likely " + clip.label
      : clip.kind === "animal"
        ? "Unidentified animal"
        : cap(clip.kind))
  );
}
function clipUrl(c) {
  return "v1/movie/" + c.id;
}
function preview(c) {
  return "v1/preview/" + c.id;
}
function nudgeWarning(state) {
  if (state.problem) content.append(el("p", "caution", state.problem + "."));
}
function viewLink(label, view, fn) {
  const a = el("a", "jump", label);
  a.href = routing.url(view).href;
  a.addEventListener("click", (e) => {
    if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    fn?.();
    routing.go(view);
  });
  return a;
}
function refreshLinks() {
  const nav = document.querySelector("nav");
  navigation = mountNavigation(nav, {
    label: "Timeline",
    active,
    items: Object.entries(tabs).map(([id, { label }]) => ({
      id,
      label,
      href: routing.url(id).href,
    })),
    onNavigate: (id, event) => {
      event.preventDefault();
      routing.go(id);
    },
  });
  if (embedded) createViewMenu(nav, { actions: [refresh] });
}
const refresh = button("Refresh", () => load());
const shell = mountAppShell({
  viewBar: document.querySelector("nav"),
  name: "Timeline",
  header: document.querySelector("header"),
  footer: document.querySelector("footer"),
  sourceUrl: "https://github.com/jessfraz/ha-timeline",
  version: document.querySelector('meta[name="version"]').content,
  icon: "mark.svg?v=__HA_APP_ASSET_ID__",
  actions: [refresh],
  status: "Connecting…",
});
const embedded = Boolean(document.querySelector(".kit-view-bar"));
const tools = document.querySelector(".header-actions");
const routing = createAppNavigation({
  scope: "timeline",
  parse: (path) =>
    path === "/"
      ? "wildlife"
      : Object.hasOwn(tabs, path.slice(1))
        ? path.slice(1)
        : null,
  format: (route) => (route === "wildlife" ? "/" : "/" + route),
  fallback: () => "wildlife",
  onHostChange: refreshLinks,
  render: (route) => {
    if (route !== active) {
      pageLimit = 24;
      if (dialog.open) dialog.close();
      liveOpen = false;
    }
    active = route;
    navigation?.setActive(active);
    if (data) render();
  },
});
refreshLinks();
routing.start();

async function load(quiet = false) {
  if (refreshing || inFlight || dialog.open) return;
  refreshing = true;
  if (!quiet) setButtonBusy(refresh, true);
  try {
    const response = await fetch("v1/timeline", {
      cache: "no-store",
      redirect: "error",
    });
    if (!response.ok) throw Error("Timeline unavailable");
    const value = await response.json();
    if (inFlight || dialog.open) return;
    data = value;
    loadedAt = performance.now();
    cameraById = new Map(data.cameras.map((c) => [c.entity, c]));
    encounters = groupClips(visibleWildlife(data));
    $("notice").hidden = true;
    const problem = Object.values(data.status).some((s) => s?.problem);
    shell.setStatus(
      (problem ? "Partial · " : "Updated ") + clock(data.now),
      problem ? "stale" : "ok",
    );
    content.removeAttribute("aria-busy");
    if (
      !quiet ||
      active === "day" ||
      (!content.contains(document.activeElement) &&
        !liveOpen &&
        window.scrollY < 100)
    )
      render();
    if (quiet && liveOpen && follow) chooseFollow();
  } catch {
    if (!data)
      content.replaceChildren(notice("Timeline couldn’t load. Try Refresh."));
    else
      setNotice(
        $("notice"),
        "Refresh failed. Showing the previous timeline.",
        "warning",
      );
    shell.setStatus("Refresh failed", "error");
  } finally {
    refreshing = false;
    if (!quiet) setButtonBusy(refresh, false);
  }
}
function render() {
  revision++;
  clearTimeout(weatherExpiry);
  stopLive();
  loader.reset();
  content.replaceChildren();
  if (embedded) tools.replaceChildren();
  content.dataset.view = active;
  document.title = tabs[active].title + " · Timeline";
  if (!data.status.history.updated && !data.status.history.problem)
    content.append(paragraph("Reading Home Assistant…"));
  ({ wildlife, rewind, guide: fieldGuide, parcels: packagesView, day: today })[
    active
  ]();
}

function play(clips, index, opener) {
  if (!clips.length) return;
  lastFocus = opener;
  reviewsChanged = false;
  playlist = clips;
  current = index;
  if (!dialog.open) dialog.showModal();
  showClip(true);
}
function playButton(text, clips, cls = "") {
  const b = button(text, (el) => play(clips, 0, el), cls);
  b.disabled = !clips.length;
  return b;
}
function describeClip(c) {
  $("clipTitle").textContent = label(c);
  $("clipDetail").textContent = [
    date(c.at),
    cam(c.camera),
    c.count > 1 ? "Up to " + count(c.count, "animal") + " in one frame" : "",
    c.correction
      ? "Reviewed"
      : c.score
        ? "Model score " + c.score.toFixed(2)
        : "",
  ]
    .filter(Boolean)
    .join(" · ");
}
function showClip(autoplay) {
  const c = playlist[current];
  dialog.querySelector(".dialog-body").scrollTop = 0;
  describeClip(c);
  $("clipStatus").textContent = "Preparing recording…";
  $("feedback").hidden = true;
  const form = $("correction");
  form.hidden = c.kind !== "animal";
  form.elements.label.value = c.correction || "";
  form.elements.label.oninput = () => movie.pause();
  form.elements.label.placeholder = c.label
    ? "Model: " + c.label
    : "Enter a species";
  const actions = $("playActions");
  actions.replaceChildren();
  if (playlist.length > 1) {
    const previous = button("Previous", () => {
      current--;
      showClip(true);
    });
    const next = button("Next", () => {
      current++;
      showClip(true);
    });
    previous.disabled = !current;
    next.disabled = current === playlist.length - 1;
    actions.append(
      previous,
      short(current + 1 + " / " + playlist.length),
      next,
    );
  }
  actions.append(
    button(c.favorite ? "Remove favorite" : "Save favorite", () =>
      editClip(c, { favorite: !c.favorite }),
    ),
  );
  if (c.correction)
    actions.append(button("Use model", () => editClip(c, { label: "" })));
  movie.onerror = () => {
    $("clipStatus").textContent =
      "Recording unavailable. It may have expired in Protect.";
  };
  movie.onloadedmetadata = () => {
    $("clipStatus").textContent =
      "Silent replay · " + duration(Math.round(movie.duration));
  };
  movie.poster = preview(c);
  movie.src = clipUrl(c);
  if (autoplay)
    movie.play().catch(() => {
      if (!movie.error && dialog.open && playlist[current] === c)
        $("clipStatus").textContent = "Press play to watch.";
    });
}
async function editClip(c, patch) {
  if (inFlight) return;
  inFlight = true;
  const disabled = [...dialog.querySelectorAll("button, input")].filter(
    (e) => !e.disabled && e.id !== "close",
  );
  disabled.forEach((e) => (e.disabled = true));
  try {
    const response = await fetch("v1/clips/" + c.id, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(patch),
      redirect: "error",
    });
    if (!response.ok) throw Error("Cannot save");
    // A manual time lookup may have returned a second copy of this row.
    const rows = [
      c,
      data.clips.find((row) => row.id === c.id),
      windowResult?.clips.find((row) => row.id === c.id),
    ];
    for (const row of rows.filter(Boolean)) {
      if ("label" in patch) row.correction = patch.label || null;
      else row.favorite = patch.favorite;
    }
    if (patch.favorite && !rows[1]) data.clips.push(c);
    reviewsChanged = true;
    if (dialog.open && playlist[current] === c) {
      describeClip(c);
      const lines = $("playActions").querySelectorAll("button");
      for (const b of lines)
        if (/favorite/.test(b.textContent))
          b.textContent = c.favorite ? "Remove favorite" : "Save favorite";
      if ("label" in patch) {
        $("correction").elements.label.value = c.correction || "";

        for (const b of lines) if (b.textContent === "Use model") b.remove();
        if (c.correction)
          $("playActions").append(
            button("Use model", () => editClip(c, { label: "" })),
          );
      }
      setNotice(
        $("feedback"),
        "label" in patch
          ? "Identification saved."
          : c.favorite
            ? "Saved on the Home Assistant host, outside backups."
            : "Removed from favorites.",
      );
    }
  } catch {
    setNotice(
      $("feedback"),
      "Couldn’t save. Check recording availability and storage.",
      "error",
    );
  } finally {
    disabled.forEach((e) => (e.disabled = false));
    inFlight = false;
    if (reviewsChanged && !dialog.open) render();
  }
}
$("correction").onsubmit = (e) => {
  e.preventDefault();
  editClip(playlist[current], {
    label: e.currentTarget.elements.label.value.trim(),
  });
};
movie.onended = () => {
  const form = $("correction");
  if (
    !dialog.open ||
    inFlight ||
    (!form.hidden &&
      (form.elements.label === document.activeElement ||
        form.elements.label.value !== (playlist[current].correction || "")))
  )
    return;
  if (current + 1 < playlist.length) {
    current++;
    showClip(true);
  }
};
$("close").onclick = () => dialog.close();
dismissOnBackdrop(dialog, () => dialog.close());
dialog.onclose = () => {
  movie.pause();
  movie.onerror = null;
  movie.removeAttribute("src");
  movie.removeAttribute("poster");
  movie.load();
  const id = lastFocus?.dataset.clip;
  const action = lastFocus?.id;
  if (lastFocus?.isConnected) lastFocus.focus({ preventScroll: true });
  encounters = groupClips(visibleWildlife(data));
  if (reviewsChanged || ["wildlife", "guide"].includes(active)) {
    render();
    (
      (id && content.querySelector('[data-clip="' + CSS.escape(id) + '"]')) ||
      (action && $(action)) ||
      content.querySelector("button:not([disabled])")
    )?.focus({ preventScroll: true });
  }
};

function thumb(c, eager = false) {
  return loader.frame({
    source: preview(c),
    alt: label(c) + " at " + cam(c.camera),
    eager,
  });
}
function visitName(group) {
  return group.named ? cap(group.name)
    : group.name ? "Likely " + group.name : "Unidentified animal";
}

function feature(clip, name, subtitle, clips, saved) {
  const index = clips.findIndex((item) => item.id === clip.id);
  const action = button("", (opener) => play(clips, Math.max(0, index), opener), "shot lead");
  action.dataset.clip = clip.id;
  action.setAttribute("aria-label", "Play " + name + " · " + subtitle);
  const frame = el(
    "div", "image", thumb(clip, true),
    el("span", "play", "▶ " + (clips.length > 1
      ? count(clips.length, "clip") : duration(clip.duration || 1))),
  );
  if (saved) frame.append(el("span", "saved", "★ Saved"));
  action.append(
    frame,
    el("div", "caption", el("strong", "", name), short(subtitle)),
  );
  return action;
}

// Browsing is separate from playback. Keep the strip mounted when choosing
// another still so keyboard focus and the scroll position stay in place.
function strip(items, selected, describe, select, more) {
  const row = el("div", "filmstrip");
  row.setAttribute("role", "group");
  row.setAttribute("aria-label", "Recording previews");
  for (const item of items) {
    const clip = item.best || item;
    const choice = button("", (target) => {
      for (const option of row.querySelectorAll("[aria-pressed]"))
        option.setAttribute("aria-pressed", String(option === target));
      select(item);
      target.scrollIntoView({ block: "nearest", inline: "nearest" });
    }, "frame");
    const text = describe(item);
    choice.append(thumb(clip), short(clock(item.at)));
    choice.dataset.preview = clip.id;
    choice.setAttribute("aria-label", text);
    choice.title = text;
    choice.setAttribute("aria-pressed", String(clip.id === selected));
    row.append(choice);
  }
  if (more) row.append(button("Show more", more, "quiet"));
  return row;
}
function revealFrame(row) {
  const target = row.querySelector('[aria-pressed="true"]');
  if (!target) return;
  if (row.scrollHeight > row.clientHeight + 1) {
    row.scrollTop = Math.max(0, target.offsetTop - row.clientHeight / 2);
  } else if (target !== row.firstElementChild) {
    row.scrollLeft = Math.max(0, target.offsetLeft - row.clientWidth / 2 + target.offsetWidth / 2);
  }
}

function visitsGallery(filtered, controls) {
  const visits = filtered.slice(0, pageLimit);
  const current = visits.find((visit) =>
    visit.clips.some((clip) => clip.id === featuredId),
  ) || visits[0];
  const stage = el("div", "stage");
  stage.setAttribute("aria-live", "polite");
  const describe = (visit) =>
    visitName(visit) + " · " + cam(visit.best.camera) + " · " + date(visit.at);
  function select(visit) {
    const cameras = [...new Set(visit.clips.map((clip) => cam(clip.camera)))];
    const subtitle = [
      cameras.join(" → "), date(visit.at),
      visit.count > 1 && "Up to " + visit.count + " in frame",
      solarTime(visit.at, data.changes),
    ].filter(Boolean).join(" · ");
    stage.replaceChildren(
      feature(visit.best, visitName(visit), subtitle, visit.clips, visit.saved),
    );
  }
  function expand() {
    const index = pageLimit;
    pageLimit += 24;
    render();
    content.querySelectorAll(".frame")[index]?.focus();
  }
  select(current);
  const row = strip(visits, current.id, describe, (visit) => {
    featuredId = visit.id;
    select(visit);
  }, filtered.length > pageLimit ? expand : null);
  content.append(el("div", "gallery", stage, row, controls));
  revealFrame(row);
}

function showMore(length) {
  if (length <= pageLimit) return;
  const b = button("Show more", () => {
    const anchor = pageLimit;
    pageLimit += 24;
    render();
    const parcel = content.querySelectorAll(".parcel")[anchor];
    if (parcel) {
      parcel.tabIndex = -1;
      parcel.focus();
    }
  });
  content.append(el("div", "more", b));
}
function filterToggle(name, panel, open, changed) {
  panel.id = name;
  const toggle = button(
    "",
    () => {
      panel.hidden = !panel.hidden;
      changed(!panel.hidden);
      update();
    },
    "quiet filter-toggle",
  );
  toggle.setAttribute("aria-controls", name);
  function update() {
    toggle.setAttribute("aria-expanded", String(!panel.hidden));
    const label = panel.hidden ? "Filters" : "Hide filters";
    if (embedded) setButtonIcon(toggle, "search", label);
    else toggle.textContent = label;
  }
  panel.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.isComposing || event.defaultPrevented) return;
    event.preventDefault();
    toggle.click();
    toggle.focus();
  });
  panel.hidden = !open;
  update();
  if (embedded) {
    tools.append(toggle);
    return null;
  }
  return toggle;
}
function wildlife() {
  const last = overnight(data);
  const available = guide(encounters).map((s) => [s.name, cap(s.name)]);
  if (!available.some(([name]) => name === speciesFilter)) speciesFilter = "";
  const visits =
    wildlifePeriod === "saved"
      ? groupClips(visibleWildlife(data, { favorites: true }))
      : encounters;
  const filtered = visits.filter((e) => {
    if (speciesFilter && (e.name || "Unidentified") !== speciesFilter)
      return false;
    if (wildlifePeriod === "night")
      return last && e.end >= last.start && e.at <= last.end;
    if (wildlifePeriod === "week") return e.end >= data.now - 7 * 86400;
    return true;
  });
  const periods = [
    ["all", "All visits"],
    ["night", "Overnight"],
    ["week", "Past 7 days"],
    ["saved", "Favorites"],
  ];
  const filters = el(
    "div",
    "filters visit-filters",
    control(
      "Show",
      choices(periods, wildlifePeriod, (v) => {
        wildlifePeriod = v;
        pageLimit = 24;
        render();
        $("visitFilters")
          .querySelector("select")
          ?.focus({ preventScroll: true });
      }),
    ),
    control(
      "Species",
      choices([["", "All species"], ...available], speciesFilter, (v) => {
        speciesFilter = v;
        pageLimit = 24;
        render();
        $("visitFilters")
          .querySelector("label:last-child select")
          ?.focus({ preventScroll: true });
      }),
    ),
  );
  const toggle = filterToggle(
    "visitFilters",
    filters,
    showVisitFilters,
    (open) => {
      showVisitFilters = open;
    },
  );
  const summary = [
    count(filtered.length, "encounter"),
    speciesFilter && cap(speciesFilter),
    wildlifePeriod !== "all" &&
      periods.find(([id]) => id === wildlifePeriod)?.[1],
    data.status.pending && data.status.pending + " processing",
  ]
    .filter(Boolean)
    .join(" · ");
  const best = playButton("Play highlights", highlights(filtered));
  best.id = "highlights";
  const all = playButton("Play all", fullReel(filtered), "quiet");
  all.id = "reel";
  const controls = el("div", "watch-actions", best, all);
  const visible = data.cameras.filter((c) => c.wildlife);
  if (visible.length) {
    const live = button(
      liveOpen ? "Hide live" : "Watch live",
      () => {
        liveOpen = !liveOpen;
        render();
        content.querySelector(".live-toggle")?.focus({ preventScroll: true });
      },
      "quiet live-toggle",
    );
    live.setAttribute("aria-expanded", String(liveOpen));
    controls.append(live);
  }
  content.append(
    el(
      "div",
      "watch-heading",
      title("Wildlife", embedded ? null : summary),
      toggle,
      filters,
    ),
  );
  nudgeWarning(data.status.cameras);
  if (data.classify) nudgeWarning(data.status.labels);
  if (data.status.live.problem) nudgeWarning(data.status.live);
  if (embedded && (speciesFilter || wildlifePeriod !== "all")) {
    tools.querySelector(".filter-toggle").classList.add("kit-filtered");
    content.append(paragraph(summary));
  }
  if (liveOpen || !filtered.length) content.append(controls);
  if (liveOpen) livePanel(visible);
  if (!filtered.length) {
    const text = data.status.pending
      ? "Identifying recent visits locally. Check back shortly."
      : wildlifePeriod === "saved"
        ? "Save a clip while watching to keep a copy."
        : visible.length
          ? "No playable encounters in this selection."
          : "Choose wildlife cameras in the app configuration.";
    content.append(notice(text));
    return;
  }
  visitsGallery(filtered, liveOpen ? null : controls);
  if (embedded && !speciesFilter && wildlifePeriod === "all")
    content.append(paragraph(summary));
  const uncertain = data.clips.filter(
    (c) => c.kind === "animal" && c.status === "unreadable",
  ).length;
  if (uncertain)
    content.append(
      paragraph(count(uncertain, "recording") + " could not be analyzed."),
    );
  content.append(
    el(
      "details", "explanation",
      el("summary", "", "About encounters and favorites"),
      paragraph("Species are suggestions unless reviewed. Nearby recordings are grouped together."),
      paragraph("Favorites stay on the app host after the original expires. Media isn’t included in HA backups."),
    ),
  );
}
function stopLive() {
  clearTimeout(liveTimer);
  pendingLive?.abort();
  pendingLive = null;
  const image = $("liveImage");
  if (image?.src?.startsWith("blob:")) URL.revokeObjectURL(image.src);
}
function chooseFollow() {
  const next = data.realtime.find((id) => cameraById.get(id)?.wildlife);
  if (next && next !== liveCamera && $("liveSelect")) {
    liveCamera = next;
    $("liveSelect").value = next;
    stopLive();
    paintLive();
  }
}
function livePanel(cameras) {
  if (!cameras.length) return;
  if (!cameras.some((c) => c.entity === liveCamera))
    liveCamera = encounters[0]?.best.camera || cameras[0].entity;
  const s = choices(
    cameras.map((c) => [c.entity, c.name]),
    liveCamera,
    (v) => {
      liveCamera = v;
      follow = false;
      render();
    },
  );
  s.id = "liveSelect";
  const chk = el("input");
  chk.type = "checkbox";
  chk.checked = follow;
  chk.onchange = () => {
    follow = chk.checked;
    if (follow) chooseFollow();
  };
  const img = el("img");
  img.id = "liveImage";
  img.alt = "Waiting for a live image";
  const status = el("p", "meta", "Fetching current frame…");
  status.id = "liveText";
  content.append(
    el(
      "section",
      "panel live",
      el(
        "div",
        "actions",
        control("Live camera", s),
        el("label", "follow", chk, " Follow animal detections"),
      ),
      img,
      status,
    ),
  );
  if (follow) chooseFollow();
  if (!pendingLive) paintLive();
}
async function paintLive() {
  const rev = revision,
    id = liveCamera;
  const controller = new AbortController();
  pendingLive = controller;
  const image = $("liveImage");
  if (!image) return;
  const retired = () =>
    controller.signal.aborted || rev !== revision || id !== liveCamera;
  try {
    if (!document.hidden && !dialog.open) {
      const r = await fetch("v1/live/" + encodeURIComponent(id), {
        signal: controller.signal,
        cache: "no-store",
      });
      if (!r.ok) throw Error("No frame");
      const b = await r.blob();
      if (retired()) return;
      const old = image.src;
      image.alt = cam(id);
      image.src = URL.createObjectURL(b);
      if (old.startsWith("blob:")) URL.revokeObjectURL(old);
      $("liveText").textContent =
        "Live snapshots · " + clock(Date.now() / 1000, true);
    }
  } catch {
    if (!retired())
      $("liveText").textContent = "Live frame unavailable. Retrying…";
  }
  if (!retired()) liveTimer = setTimeout(paintLive, 3000);
}

function evidence(clips, instant) {
  const group = el("div", "evidence");
  for (const [i, c] of clips.slice(0, 8).entries()) {
    const b = button("", (el) => play(clips, i, el), "thumb");
    const delta = instant == null ? 0 : Math.round((c.at - instant) / 60);
    b.append(
      thumb(c),
      el(
        "span",
        "",
        cam(c.camera),
        short(
          (instant == null ? date(c.at) : clock(c.at, true)) +
            (delta ? " · " + (delta > 0 ? "+" : "") + delta + "m" : ""),
        ),
      ),
    );
    group.append(b);
  }
  return group;
}
function story(e) {
  const row = el("article", "story");
  row.tabIndex = -1;
  const lead = el(
    "div",
    "when",
    el("time", "", clock(e.at, true)),
    short(day(e.at)),
  );
  const details = el("div", "body", el("span", "eyebrow", e.kind));
  const wildlifeItem = e.kind === "Wildlife";
  const desc = [
    e.detail,
    e.end && !e.seed ? duration(e.end - e.at) : "",
    e.weather,
  ]
    .filter(Boolean)
    .join(" · ");
  const head = el(
    "strong",
    "",
    wildlifeItem
      ? e.name !== "Animal" && !e.named
        ? "Likely " + e.name
        : cap(e.name)
      : e.name,
  );
  details.append(head, short(desc));
  if (e.seed)
    details.append(
      short("In progress when records began. Start time unknown."),
    );
  if (e.clips?.length) {
    const b = playButton(
      "Play " + count(e.clips.length, "clip"),
      e.clips,
      "quiet",
    );
    details.append(el("div", "actions", b));
  }
  row.append(lead, details);
  if (e.clips?.length) {
    const c = e.best || e.clips[0];
    const shot = button("", (el) => play(e.clips, 0, el), "preview");
    shot.append(thumb(c));
    shot.setAttribute("aria-label", "View " + cam(c.camera));
    row.append(shot);
  }
  return row;
}
function rewind() {
  const end = data.now,
    last = overnight(data),
    left = departure(data);
  const periods = [
    ["day", "Last 24 hours"],
    ["week", "Last 7 days"],
    ["archive", "All history"],
  ];
  const saved = data.clips.filter(
    (c) =>
      c.kind !== "animal" && c.favorite && cameraById.get(c.camera)?.replay,
  );
  if (saved.length) periods.push(["saved", "Saved access clips"]);
  if (last) periods.splice(1, 0, ["night", "Overnight"]);
  if (left) periods.splice(1, 0, ["away", "Since departure"]);
  periods.push(["date", "Choose date"]);
  if (!periods.some(([id]) => id === period)) period = "day";
  let from =
    period === "away"
      ? left
      : period === "night"
        ? last.start
        : end -
          86400 *
            (period === "day" ? 1 : period === "week" ? 7 : data.history_days);
  let to = period === "night" ? last.end : end;
  const controls = el(
    "div",
    "actions",
    control(
      "Range",
      choices(periods, period, (v) => {
        period = v;
        scrub = null;
        pageLimit = 24;
        render();
      }),
    ),
  );
  if (period === "saved") {
    content.append(
      el(
        "div",
        "title-line rewind-heading",
        title("House Rewind", count(saved.length, "saved access clip")),
        controls,
      ),
      el(
        "section",
        "panel",
        evidence(saved, null),
        playButton("Play saved clips", saved),
      ),
      paragraph(
        "Saved on the Home Assistant host. These recordings are not part of Home Assistant backups.",
      ),
    );
    return;
  }
  if (period === "date") {
    const input = el("input");
    input.type = "date";
    input.max = localDay(data.now, data.timezone);
    input.min = localDay(data.now - data.history_days * 86400, data.timezone);
    chosenDate ||= input.max;
    input.value = chosenDate;
    input.onchange = () => {
      if (input.value && input.validity.valid) {
        chosenDate = input.value;
        scrub = null;
        render();
      }
    };
    controls.append(control("Date", input));
    // Find local day boundaries without assuming a fixed UTC offset or 24h day.
    const center = Date.parse(chosenDate + "T12:00:00Z") / 1000;
    const boundary = (cmp) => {
      let lo = center - 36 * 3600,
        hi = center + 36 * 3600;
      while (hi - lo > 1) {
        const mid = Math.floor((lo + hi) / 2);
        if (cmp(localDay(mid, data.timezone))) hi = mid;
        else lo = mid;
      }
      return hi;
    };
    from = boundary((d) => d >= chosenDate);
    to = Math.min(end, boundary((d) => d > chosenDate) - 1);
  }
  content.append(
    el(
      "div",
      "title-line rewind-heading",
      title(
        "House Rewind",
        date(from) + " to " + date(to),
      ),
      controls,
    ),
  );
  nudgeWarning(data.status.history);
  const slider = el("input");
  slider.type = "range";
  slider.min = from;
  slider.max = to;
  slider.step = 1;
  slider.value = Math.max(from, Math.min(scrub ?? to, to));
  slider.setAttribute("aria-label", "Rewind to time");
  const selected = el("output", "instant");
  const state = el("div", "snapshot");
  state.tabIndex = 0;
  state.setAttribute("role", "region");
  state.setAttribute("aria-labelledby", "stateTitle");
  const stateTitle = el("summary", "", "House at this time");
  stateTitle.id = "stateTitle";
  const details = el(
    "details",
    "statePanel kit-disclosure",
    stateTitle,
    state,
  );
  const reset = button("End", () => {
    slider.value = to;
    scrub = null;
    draw();
  });
  const f = el("input");
  f.type = "search";
  f.placeholder = "Search doors, species, weather…";
  f.value = search;
  const types = [
    "Access",
    "Wildlife",
    "Packages",
    "Maintenance",
    "Weather",
    "House",
  ];
  const kind = choices(
    [["", "All events"], ...types.map((t) => [t, t])],
    typeFilter,
    (v) => {
      typeFilter = v;
      pageLimit = 24;
      draw();
    },
  );
  const feed = el("section", "stream");
  const history = el("div", "history");
  const scene = el("div", "stage");
  let frames = [];
  function updateScene(at) {
    const clip = frames.find((item) => item.at <= at);
    if (!clip) {
      if (frames.length) scene.replaceChildren(notice("No earlier recording in this range."));
      return;
    }
    if (clip.id === scene.firstElementChild?.dataset.clip) return;
    scene.replaceChildren(feature(
      clip, label(clip), cam(clip.camera) + " · Recorded " + date(clip.at),
      [clip], clip.favorite,
    ));
  }
  const header = el("div", "scrub", selected, slider, reset);
  const toolbar = el(
    "div",
    "filters",
    control("Search", f),
    control("Category", kind),
  );
  const toggle = filterToggle(
    "eventFilters",
    toolbar,
    showEventFilters || !!(typeFilter || search),
    (open) => {
      showEventFilters = open;
    },
  );
  const overview = el(
    "div",
    "kit-overview",
    el("div", "playhead", scene, header, history),
    details,
  );
  adaptDisclosure(details);
  content.append(el("section", "panel transport", toggle, toolbar, overview), feed);
  function previewState() {
    const at = Number(slider.value);
    selected.textContent = day(at) + " · " + clock(at, true);
    slider.setAttribute("aria-valuetext", selected.textContent);
    const states = stateAt(data.changes, at);
    state.replaceChildren();
    for (const c of [...states.values()].sort((a, b) =>
      a.name.localeCompare(b.name),
    )) {
      if (["unknown", "unavailable"].includes(c.value)) continue;
      state.append(
        el(
          "div",
          "pair",
          el("span", "", c.name),
          el("strong", "", c.value.replaceAll("_", " ")),
        ),
      );
    }
    if (!state.children.length)
      state.append(notice("No recorded state at this time."));
  }
  function draw() {
    previewState();
    loader.reset();
    feed.replaceChildren();
    const events = findEvents(
      incidents(data, Number(slider.value)).filter(
        (x) =>
          (x.ongoing || (x.end ?? x.at) >= from) &&
          (!typeFilter || x.kind === typeFilter),
      ),
      search,
    );
    frames = recordingTrail(events, from, Number(slider.value));
    scene.replaceChildren();
    updateScene(Number(slider.value));
    history.replaceChildren();
    if (frames.length > 1) {
      const row = strip(frames.slice(0, pageLimit), frames[0].id,
        (clip) => label(clip) + " · " + cam(clip.camera) + " · " + date(clip.at),
        (clip) => {
          scrub = clip.at;
          slider.value = scrub;
          draw();
          slider.focus({ preventScroll: true });
        });
      history.append(row);
    }
    if (embedded)
      tools.querySelector(".filter-toggle").classList.toggle("kit-filtered", Boolean(typeFilter || search));
    const results = [
      count(events.length, "event"),
      typeFilter,
      search && "“" + search + "”",
    ].filter(Boolean);
    feed.append(sectionTitle(results.join(" · ")));
    if (!events.length)
      feed.append(notice("No recorded matches in this window."));
    for (const item of events.slice(0, pageLimit)) feed.append(story(item));
    if (events.length > pageLimit)
      feed.append(
        button("Show more", () => {
          pageLimit += 24;
          draw();
        }),
      );
  }
  let previewTimer;
  slider.oninput = () => {
    scrub = Number(slider.value);
    clearTimeout(previewTimer);
    previewTimer = setTimeout(() => {
      if (slider.isConnected) updateScene(Number(slider.value));
    }, 120);
    previewState();
  };
  slider.onchange = () => { clearTimeout(previewTimer); draw(); };
  f.oninput = () => {
    search = f.value;
    pageLimit = 24;
    draw();
  };
  draw();
  content.append(
    paragraph(
      "Times are local to Home Assistant. A phone leaving home doesn’t establish that the house was empty. Missing history is not an all-clear.",
    ),
  );
}
let chosenTime = "",
  windowResult;
function localMinute(at) {
  return (
    localDay(at, data.timezone) +
    "T" +
    format(at, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" })
  );
}
function packageLookup(deliveries) {
  const input = el("input");
  input.type = "datetime-local";
  input.required = true;
  input.min = localMinute(data.now - data.camera_days * 86400 + 60);
  input.max = localMinute(data.now);
  input.value =
    chosenTime ||
    localMinute(
      deliveries.find((p) => p.at > data.now - data.camera_days * 86400)?.at ||
        data.now,
    );
  const submit = el("button", "", "Find footage");
  submit.type = "submit";
  const result = el("div", "window-result");
  const message = paragraph("");
  message.setAttribute("role", "status");
  const form = el(
    "form",
    "window-search",
    control("Check a local time", input),
    submit,
  );
  function show() {
    result.replaceChildren();
    if (!windowResult || windowResult.when !== input.value) {
      message.textContent =
        "Use the clock at home (" +
        data.timezone +
        "). Changing the time here won’t edit a shipment.";
      return;
    }
    const { at, clips } = windowResult;
    message.textContent = clips.length
      ? count(clips.length, "nearby recording") + " · " + date(at)
      : "No indexed clips around " + date(at) + ".";
    if (clips.length)
      result.append(evidence(clips, at), playButton("Play all", clips));
  }
  input.oninput = () => {
    chosenTime = input.value;
    show();
  };
  form.onsubmit = async (e) => {
    e.preventDefault();
    const when = input.value;
    if (!when || !input.validity.valid || submit.disabled) return;
    chosenTime = when;
    result.replaceChildren();
    setButtonBusy(submit, true);
    message.textContent = "Looking for recordings…";
    try {
      const r = await fetch("v1/delivery-window/" + encodeURIComponent(when), {
        cache: "no-store",
        redirect: "error",
      });
      if (r.status === 400) {
        message.textContent =
          "Choose a time in the recording window, outside a clock change.";
        return;
      }
      if (!r.ok) throw Error("Lookup failed");
      const value = await r.json();
      if (when === input.value && form.isConnected) {
        windowResult = { when, ...value };
        show();
      }
    } catch {
      message.textContent = "Couldn’t read recordings. Try again.";
    } finally {
      setButtonBusy(submit, false);
    }
  };
  show();
  const lookup = el(
    "details",
    "panel lookup",
    el("summary", "", "Find footage by time"),
    form,
    message,
    result,
  );
  lookup.open = !deliveries.length || !!chosenTime;
  content.append(lookup);
  return (at) => {
    lookup.open = true;
    chosenTime = localMinute(at);
    input.value = chosenTime;
    show();
    input.focus();
    form.scrollIntoView({ block: "center" });
  };
}
function packagesView() {
  const deliveries = parcels(data);
  content.append(
    title(
      "Package Detective",
      "Recordings within 10 minutes of each delivery scan.",
    ),
  );
  nudgeWarning(data.status.packages);
  nudgeWarning(data.status.cameras);
  if (
    !data.status.cameras.updated &&
    !data.status.cameras.problem &&
    data.cameras.length
  )
    content.append(
      paragraph(
        "Camera indexing is still in progress. Older recordings may appear later.",
      ),
    );
  const adjust = data.cameras.some((c) => c.delivery)
    ? packageLookup(deliveries)
    : null;
  const saved = data.clips.filter(
    (c) =>
      c.kind !== "animal" && c.favorite && cameraById.get(c.camera)?.delivery,
  );
  if (saved.length)
    content.append(
      el(
        "details",
        "panel recordings",
        el("summary", "", count(saved.length, "saved clip")),
        evidence(saved, null),
        playButton("Play saved clips", saved),
      ),
    );
  if (!deliveries.length)
    content.append(
      notice(
        data.packages
          ? "No timestamped inbound delivery scans in this window."
          : "Enable Packages in the app options to match carrier scans.",
      ),
    );
  const host = homeAssistantReviewHost();
  for (const p of deliveries.slice(0, pageLimit)) {
    const name = el("h2", "", p.title);
    const row = el(
      "article",
      "panel parcel",
      el("div", "eyebrow", cap(p.carrier) + " · " + date(p.at)),
      name,
    );
    const url = host?.panelUrl(
      "packages",
      "/packages/" + encodeURIComponent("shipment=" + p.id),
    );
    if (url) {
      const a = el("a", "jump", "View shipment");
      a.href = url;
      a.target = "_top";
      a.onclick = (e) => {
        if (!e.metaKey && !e.ctrlKey && host.navigate(url)) e.preventDefault();
      };
      row.append(a);
    }
    const clips = p.clips;
    if (p.location_match)
      row.append(
        paragraph(
          "Carrier area matches. Check the footage to confirm the drop-off.",
        ),
      );
    if (!p.location_match)
      row.append(
        paragraph(
          "Destination not verified. Check the shipment before comparing local footage.",
        ),
      );
    if (clips.length) {
      const summary = p.location_match
        ? count(clips.length, "nearby recording")
        : "Compare at this address";
      const expand = el("details", "recordings", el("summary", "", summary));
      const fill = () => {
        if (expand.open && expand.children.length === 1)
          expand.append(evidence(clips, p.at), playButton("Play all", clips));
      };
      expand.ontoggle = fill;
      if (p.location_match && p === deliveries[0]) {
        expand.open = true;
        fill();
      }
      row.append(expand);
    } else row.append(paragraph("No indexed recordings near this scan."));
    if (adjust && p.at > data.now - data.camera_days * 86400)
      row.append(button("Adjust search time", () => adjust(p.at), "quiet"));
    content.append(row);
  }
  showMore(deliveries.length);
  content.append(
    paragraph(
      "A scan, a gate event or a person on camera does not prove delivery of a particular box.",
    ),
  );
}
function fieldGuide() {
  const list = guide(encounters);
  content.append(
    el(
      "div",
      "title-line",
      title(
        "Field guide",
        count(encounters.length, "visit") + " in the retained wildlife history",
      ),
      playButton("Play Wildlife Wrapped", highlights(encounters, 36)),
    ),
  );
  if (!encounters.length) {
    content.append(
      notice("Sightings appear here once there are wildlife recordings."),
    );
    return;
  }
  const grid = el("div", "guide kit-gallery");
  for (const s of list) {
    const c = s.best.best;
    const name = viewLink(cap(s.name), "wildlife", () => {
      speciesFilter = s.name;
      wildlifePeriod = "all";
    });
    const front = button("", (b) => play(s.best.clips, 0, b), "preview");
    front.dataset.clip = c.id;
    front.setAttribute("aria-label", "Watch " + s.name);
    front.append(thumb(c));
    grid.append(
      el(
        "article",
        "species",
        front,
        el("h2", "", name),
        short(count(s.rows.length, "visit")),
        paragraph("First " + day(s.first, true) + " · Latest " + date(s.last)),
      ),
    );
  }
  content.append(grid, sectionTitle("Activity by camera"));
  const times = el("table", "map");
  times.setAttribute("aria-label", "Wildlife encounters by camera and local hour");
  const head = el("tr", "", el("th", "", "Local hour"));
  for (let h = 0; h < 24; h += 3)
    head.append(el("th", "", String(h).padStart(2, "0")));
  times.append(el("thead", "", head));
  const body = el("tbody");
  times.append(body);
  for (const camera of data.cameras.filter((c) => c.wildlife)) {
    const row = el("tr", "", el("th", "", camera.name));
    const values = Array(8).fill(0);
    for (const g of encounters) {
      const hit = g.clips.find((c) => c.camera === camera.entity);
      if (!hit) continue;
      const hour = Number(
        format(hit.at, { hour: "2-digit", hourCycle: "h23" }),
      );
      values[Math.floor(hour / 3)]++;
    }
    for (const n of values)
      row.append(
        el("td", n > 3 ? "many" : n ? "some" : "", n ? String(n) : "·"),
      );
    body.append(row);
  }
  content.append(
    el("div", "scroller", times),
    paragraph(
      "Number of encounters per 3-hour block, not a count of individual animals. The same encounter may appear on two cameras.",
    ),
  );
}
function metric(label, value, description) {
  return el(
    "article",
    "panel metric",
    el("h3", "", label),
    el("strong", "big", value),
    paragraph(description),
  );
}
function today() {
  content.append(title("Today", null));
  const walk = data.walk;
  content.append(sectionTitle("Walk the dogs"));
  nudgeWarning(data.status.forecasts);
  if (walk) {
    const at = data.now + Math.floor((performance.now() - loadedAt) / 1000);
    const now = localDay(at, data.timezone);
    const { live, choices } = walkOptions(walk, at);
    if (live) {
      weatherExpiry = setTimeout(render, (walk.observed_at + 300 - at) * 1000);
    }
    if (walk.aqi >= 101)
      content.append(
        el(
          "p",
          "caution",
          "Current AQI is " +
            walk.aqi +
            ". Air quality may limit outdoor activity; these are weather comparisons only.",
        ),
      );
    const list = el("div", "metrics");
    if (!choices.length) list.append(notice("No current walking windows."));
    for (const [index, w] of choices.entries()) {
      const dateLabel =
        now === localDay(w.at, data.timezone) ? "" : "Tomorrow ";
      const time = w.at <= at + 60 ? "Now" : dateLabel + clock(w.at);
      list.append(
        metric(
          index === 0 ? "Best 30-minute window" : "Alternative",
          time,
          [
            Math.round(w.temperature) + walk.unit,
            Math.round(w.wind) + " " + walk.wind_unit,
            w.daylight ? "Daylight" : "After dark",
            w.rain ? "Rain possible" : w.condition.replaceAll("-", " "),
          ].join(" · "),
        ),
      );
    }
    content.append(
      list,
      paragraph(
        (live ? "Station + hourly forecast" : "Forecast only") +
          " · " +
          (walk.aqi == null
            ? "No recent local AQI"
            : "Current AQI " + walk.aqi) +
          " · Conditions can change. Not a safety rating.",
      ),
    );
    const recent = encounters.filter((x) => x.end > data.now - 6 * 3600);
    if (recent.length)
      content.append(
        viewLink(
          "Recent animal activity · " + date(recent[0].at),
          "wildlife",
          () => {
            speciesFilter = "";
            wildlifePeriod = "all";
          },
        ),
      );
  } else if (!data.status.forecasts.problem)
    content.append(notice("No hourly weather source configured."));
  content.append(sectionTitle("House efficiency"));
  nudgeWarning(data.status.energy);
  const e = data.energy;
  if (e) {
    const list = el(
      "div",
      "metrics energy",
      metric(
        "Efficiency index",
        e.score == null ? "Learning" : String(e.score),
        e.score == null
          ? "Needs three comparable hours."
          : "100 = typical. Higher means less grid energy used.",
      ),
      metric(
        "Grid import",
        e.kwh.toFixed(2) + " kWh",
        date(e.at) +
          " to " +
          clock(e.at + 3600) +
          (e.typical != null
            ? " · Typical " + e.typical.toFixed(2) + " kWh"
            : ""),
      ),
    );
    if (e.rack_watts != null)
      list.append(
        metric(
          "Rack load",
          Math.round(e.rack_watts) + " W",
          e.rack_typical != null
            ? signed(Math.round(e.rack_watts - e.rack_typical)) +
                " W compared with similar hours."
            : "Hourly average.",
        ),
      );
    content.append(
      list,
      paragraph(
        count(e.matches, "comparison") +
          " from the previous four weeks at the same local hour" +
          (e.temperature != null
            ? ", within " +
              (e.temp_unit === "°C" ? "4.4°C" : "8°F") +
              " of " +
              Math.round(e.temperature) +
              e.temp_unit
            : "") +
          (e.presence_matched ? ", with the same home/away signal" : "") +
          ". A comparison with this home, not a building rating.",
      ),
    );
  } else if (!data.status.energy.problem)
    content.append(notice("No grid energy source configured."));
}
function signed(n) {
  return n > 0 ? "+" + n : String(n);
}
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) load(true);
});
window.addEventListener("pagehide", stopLive);
// Background classification shouldn't freeze Rewind, forecasts or packages.
for (const [fast, interval] of [
  [true, 15000],
  [false, 150000],
]) {
  setInterval(() => {
    if (
      !document.hidden &&
      fast === fastRefresh(active, liveOpen, data?.status.pending)
    )
      load(true);
  }, interval);
}
load();
