/*
 * Cattho UI — lógica de la barra superior (JavaScript vanilla, sin dependencias).
 *
 * Contrato con Rust:
 *   1. JS -> Rust: window.ipc.postMessage(JSON.stringify({ type: "...", ... }))
 *   2. Rust -> JS: window.CatthoUI.render(snapshot)  (inyectado con evaluate_script)
 *
 * Seguridad: los títulos y URLs de pestañas provienen de páginas remotas. Por eso NUNCA se
 * usa innerHTML con ellos: todo se construye con createElement + textContent.
 */
(() => {
  "use strict";

  const tabsEl = document.getElementById("tabs");
  const newTabBtn = document.getElementById("new-tab");
  const formEl = document.getElementById("nav-form");
  const urlInput = document.getElementById("url-input");
  const backBtn = document.getElementById("back");
  const forwardBtn = document.getElementById("forward");
  const reloadBtn = document.getElementById("reload");
  const loadingLine = document.getElementById("loading-line");
  const dragSpace = document.getElementById("drag-space");
  const winMinBtn = document.getElementById("win-min");
  const winMaxBtn = document.getElementById("win-max");
  const winCloseBtn = document.getElementById("win-close");

  // Último snapshot recibido. Se usa para Escape y para no perder el valor real de la URL.
  let state = {
    tabs: [],
    active_id: null,
    url: "",
    title: "",
    can_back: false,
    can_forward: false,
    loading: false,
    maximized: false,
  };

  function send(command) {
    try {
      window.ipc.postMessage(JSON.stringify(command));
    } catch (_error) {
      // Sin puente IPC la UI queda inerte; no hay nada más que hacer desde JS.
    }
  }

  function displayTitle(tab) {
    const title = typeof tab.title === "string" ? tab.title.trim() : "";
    if (title) return title;
    return tab.loading ? "Cargando…" : "Nueva pestaña";
  }

  function makeTab(tab) {
    const el = document.createElement("div");
    // Clase base obligatoria: el CSS (`.tab`) y la delegación de clics (`closest(".tab")`)
    // dependen de ella. `updateTab` solo añade/quita los modificadores active/sleeping/loading.
    el.className = "tab";
    el.dataset.id = String(tab.id);
    el.setAttribute("role", "tab");
    el.tabIndex = 0;

    const sleepMark = document.createElement("span");
    sleepMark.className = "tab-sleep";
    sleepMark.textContent = "z";
    sleepMark.setAttribute("aria-hidden", "true");

    const label = document.createElement("span");
    label.className = "tab-title";

    const close = document.createElement("button");
    close.className = "tab-close";
    close.type = "button";
    close.dataset.action = "close";
    close.textContent = "×";

    el.append(sleepMark, label, close);
    updateTab(el, tab);
    return el;
  }

  /** Actualiza un nodo de pestaña ya existente sin recrearlo. */
  function updateTab(el, tab) {
    el.classList.toggle("active", Boolean(tab.active));
    el.classList.toggle("sleeping", Boolean(tab.sleeping));
    el.classList.toggle("loading", Boolean(tab.loading));
    el.setAttribute("aria-selected", tab.active ? "true" : "false");

    const title = displayTitle(tab);
    const tooltip = tab.url ? `${title}\n${tab.url}` : title;
    if (el.title !== tooltip) el.title = tooltip;

    const label = el.querySelector(".tab-title");
    if (label && label.textContent !== title) label.textContent = title;

    const close = el.querySelector(".tab-close");
    const closeLabel = `Cerrar pestaña: ${title}`;
    if (close && close.getAttribute("aria-label") !== closeLabel) {
      close.setAttribute("aria-label", closeLabel);
    }
  }

  function renderTabs(tabs) {
    // Reconciliación por id: solo se crean, mueven o eliminan los nodos que cambiaron.
    // Así no se pierde el foco ni el hover del botón que el usuario está pulsando si
    // llega un snapshot (título, carga, URL) mientras tanto. Para 1–20 pestañas es O(n).
    const existing = new Map();
    for (const el of tabsEl.children) {
      existing.set(el.dataset.id, el);
    }

    const scrollLeft = tabsEl.scrollLeft;
    const desired = [];
    for (const tab of tabs) {
      const key = String(tab.id);
      let el = existing.get(key);
      if (el) {
        existing.delete(key);
      } else {
        el = makeTab(tab);
      }
      updateTab(el, tab);
      desired.push(el);
    }

    // Nodos de pestañas que ya no existen en el snapshot.
    for (const stale of existing.values()) {
      stale.remove();
    }

    // Reordena solo lo necesario; si el orden no cambió, no se mueve ningún nodo.
    let cursor = tabsEl.firstElementChild;
    for (const el of desired) {
      if (el === cursor) {
        cursor = cursor.nextElementSibling;
      } else {
        tabsEl.insertBefore(el, cursor);
      }
    }
    tabsEl.scrollLeft = scrollLeft;
  }

  /**
   * Punto de entrada que Rust invoca tras cada cambio de estado.
   * @param {object} snapshot
   */
  function render(snapshot) {
    if (!snapshot || typeof snapshot !== "object") return;

    const previousActiveId = state.active_id;
    state = {
      tabs: Array.isArray(snapshot.tabs) ? snapshot.tabs : [],
      active_id: snapshot.active_id ?? null,
      url: typeof snapshot.url === "string" ? snapshot.url : "",
      title: typeof snapshot.title === "string" ? snapshot.title : "",
      can_back: Boolean(snapshot.can_back),
      can_forward: Boolean(snapshot.can_forward),
      loading: Boolean(snapshot.loading),
      maximized: Boolean(snapshot.maximized),
    };

    renderTabs(state.tabs);

    // Si cambió la pestaña activa, asegura que su nodo sea visible en la tira horizontal.
    if (state.active_id !== previousActiveId && state.active_id !== null) {
      for (const el of tabsEl.children) {
        if (el.dataset.id === String(state.active_id)) {
          el.scrollIntoView({ block: "nearest", inline: "nearest" });
          break;
        }
      }
    }

    backBtn.disabled = !state.can_back;
    forwardBtn.disabled = !state.can_forward;
    reloadBtn.disabled = state.active_id === null;
    loadingLine.classList.toggle("loading", state.loading);

    // Botón Maximizar/Restaurar: el estado real lo manda Rust (también cambia con Win+↑/↓ o snap).
    winMaxBtn.classList.toggle("is-maximized", state.maximized);
    const maxLabel = state.maximized ? "Restaurar" : "Maximizar";
    if (winMaxBtn.title !== maxLabel) {
      winMaxBtn.title = maxLabel;
      winMaxBtn.setAttribute("aria-label", maxLabel);
    }

    // No pisamos el campo mientras el usuario escribe. Al hacer submit hacemos blur(),
    // así el siguiente snapshot sí muestra la URL canónica.
    if (document.activeElement !== urlInput) {
      urlInput.value = state.url;
    }

    document.title = state.title ? `${state.title} · Cattho` : "Cattho";
  }

  // -------------------------------------------------------------------
  // Pestañas
  // -------------------------------------------------------------------

  function tabIdFromEvent(event) {
    const target = event.target;
    if (!(target instanceof Element)) return null;
    const tabEl = target.closest(".tab");
    if (!tabEl) return null;
    const id = Number(tabEl.dataset.id);
    return Number.isFinite(id) ? id : null;
  }

  tabsEl.addEventListener("click", (event) => {
    const target = event.target;
    if (!(target instanceof Element)) return;
    const id = tabIdFromEvent(event);
    if (id === null) return;

    if (target.closest(".tab-close")) {
      event.stopPropagation();
      send({ type: "close_tab", id });
      return;
    }
    send({ type: "select_tab", id });
  });

  // Clic central sobre una pestaña = cerrarla (como en los navegadores de escritorio).
  tabsEl.addEventListener("auxclick", (event) => {
    if (event.button !== 1) return;
    const id = tabIdFromEvent(event);
    if (id === null) return;
    event.preventDefault();
    send({ type: "close_tab", id });
  });

  tabsEl.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    const target = event.target;
    if (!(target instanceof Element) || target.closest(".tab-close")) return;
    const id = tabIdFromEvent(event);
    if (id === null) return;
    event.preventDefault();
    send({ type: "select_tab", id });
  });

  newTabBtn.addEventListener("click", () => {
    send({ type: "new_tab" });
    // Nueva pestaña = barra vacía y enfocada. Hacemos blur/submit solo cuando el usuario
    // decida navegar; mientras tanto el snapshot no pisa el campo porque tiene foco.
    urlInput.value = "";
    urlInput.focus();
  });

  // -------------------------------------------------------------------
  // Navegación
  // -------------------------------------------------------------------

  formEl.addEventListener("submit", (event) => {
    event.preventDefault();
    const value = urlInput.value.trim();
    urlInput.blur(); // permite que el snapshot muestre la URL canónica
    if (!value) {
      // Enter con el campo vacío: no se navega y se restaura la URL actual.
      urlInput.value = state.url;
      return;
    }
    send({ type: "navigate", url: value });
  });

  backBtn.addEventListener("click", () => send({ type: "back" }));
  forwardBtn.addEventListener("click", () => send({ type: "forward" }));
  reloadBtn.addEventListener("click", () => send({ type: "reload" }));

  // -------------------------------------------------------------------
  // Ventana (controles propios; no hay barra de título nativa)
  // -------------------------------------------------------------------

  winMinBtn.addEventListener("click", () => send({ type: "minimize" }));
  winMaxBtn.addEventListener("click", () => send({ type: "toggle_maximize" }));
  winCloseBtn.addEventListener("click", () => send({ type: "close_window" }));

  // Solo la zona vacía de la fila de pestañas inicia el arrastre: nunca se registra en la
  // fila completa, así pestañas, botones y rueda de desplazamiento siguen funcionando igual.
  // Segundo clic rápido (detail >= 2) = maximizar/restaurar, como en la barra nativa.
  dragSpace.addEventListener("mousedown", (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    if (event.detail >= 2) {
      send({ type: "toggle_maximize" });
    } else {
      send({ type: "drag_window" });
    }
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && document.activeElement === urlInput) {
      // Cancelar edición: restaurar la URL real y soltar el foco.
      urlInput.value = state.url;
      urlInput.blur();
    }
  });

  // -------------------------------------------------------------------
  // Arranque
  // -------------------------------------------------------------------

  window.CatthoUI = { render };
  send({ type: "ready" });
})();
