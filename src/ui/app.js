/*
 * Cattho UI — lógica de la barra superior (JavaScript vanilla, sin dependencias).
 *
 * Contrato con Rust:
 *   1. JS -> Rust: window.ipc.postMessage(JSON.stringify({ type: "...", ... }))
 *   2. Rust -> JS: window.CatthoUI.render(snapshot)  (inyectado con evaluate_script)
 *
 * Seguridad: los títulos, URLs y marcadores provienen de páginas remotas o archivos
 * importados. Por eso NUNCA se usa innerHTML con ellos: todo se construye con
 * createElement + textContent.
 *
 * Bajo consumo: sin animaciones, sin polling y sin librerías. El panel de opciones y el
 * gestor de marcadores viven en esta misma WebView; mientras están abiertos, Rust expande
 * la barra a toda la ventana y oculta temporalmente el contenido.
 */
(() => {
  "use strict";

  const appEl = document.getElementById("app");
  const tabsEl = document.getElementById("tabs");
  const newTabBtn = document.getElementById("new-tab");
  const formEl = document.getElementById("nav-form");
  const urlInput = document.getElementById("url-input");
  const backBtn = document.getElementById("back");
  const forwardBtn = document.getElementById("forward");
  const reloadBtn = document.getElementById("reload");
  const bookmarkBtn = document.getElementById("bookmark");
  const menuBtn = document.getElementById("menu-btn");
  const bookmarksBar = document.getElementById("bookmarks-bar");
  const loadingLine = document.getElementById("loading-line");
  const dragSpace = document.getElementById("drag-space");
  const winMinBtn = document.getElementById("win-min");
  const winMaxBtn = document.getElementById("win-max");
  const winCloseBtn = document.getElementById("win-close");
  const toastEl = document.getElementById("toast");
  const overlayEl = document.getElementById("overlay");
  const overlayBackdrop = document.getElementById("overlay-backdrop");
  const overlayBackBtn = document.getElementById("overlay-back");
  const overlayCloseBtn = document.getElementById("overlay-close");
  const overlayTitle = document.getElementById("overlay-title");
  const overlayBody = document.getElementById("overlay-body");
  const importFile = document.getElementById("import-file");

  const MAX_IMPORT_BYTES = 8 * 1024 * 1024;
  const MAX_BAR_ITEMS = 60;
  const MAX_MANAGER_ITEMS = 300;
  const TOAST_MS = 3500;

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
    bookmarks: [],
    bookmarks_bar_visible: false,
    bookmarked_current: false,
    can_bookmark: false,
    show_bookmarks_bar: true,
    keep_media_awake: true,
    overlay_open: false,
    notice: "",
    notice_id: 0,
  };

  // Estado local del overlay: null (cerrado), "menu" u "bookmarks".
  let overlayView = null;
  // Firma de lo último dibujado en el panel: evita reconstruir su DOM en cada snapshot
  // (los títulos de pestañas en segundo plano llegan a menudo y un clic podría perderse).
  let overlayKey = "";
  let renderedOverlayView = null;
  // Se incrementa solo cuando Rust envía una lista de marcadores nueva.
  let bookmarksEpoch = 0;
  // `true` cuando Rust ya confirmó con un snapshot que la barra está expandida.
  let overlayConfirmed = false;
  let panelNotice = "";
  let localNotice = "";
  let seenNoticeId = 0;
  let toastTimer = 0;
  let lastBarVisible = null;

  function send(command) {
    try {
      window.ipc.postMessage(JSON.stringify(command));
    } catch (_error) {
      // Sin puente IPC la UI queda inerte; no hay nada más que hacer desde JS.
    }
  }

  // -------------------------------------------------------------------
  // Pestañas
  // -------------------------------------------------------------------

  function displayTitle(tab) {
    const title = typeof tab.title === "string" ? tab.title.trim() : "";
    if (title) return title;
    return tab.loading ? "Cargando…" : "Nueva pestaña";
  }

  function makeTab(tab) {
    const el = document.createElement("div");
    // Clase base obligatoria: el CSS (`.tab`) y la delegación de clics (`closest(".tab")`)
    // dependen de ella. `updateTab` solo añade/quita los modificadores active/sleeping/loading/media.
    el.className = "tab";
    el.dataset.id = String(tab.id);
    el.setAttribute("role", "tab");
    el.tabIndex = 0;

    const sleepMark = document.createElement("span");
    sleepMark.className = "tab-sleep";
    sleepMark.textContent = "z";
    sleepMark.setAttribute("aria-hidden", "true");

    const mediaMark = document.createElement("span");
    mediaMark.className = "tab-media";
    mediaMark.textContent = "♪";
    mediaMark.setAttribute("aria-hidden", "true");

    const label = document.createElement("span");
    label.className = "tab-title";

    const close = document.createElement("button");
    close.className = "tab-close";
    close.type = "button";
    close.dataset.action = "close";
    close.textContent = "×";

    el.append(sleepMark, mediaMark, label, close);
    updateTab(el, tab);
    return el;
  }

  /** Actualiza un nodo de pestaña ya existente sin recrearlo. */
  function updateTab(el, tab) {
    el.classList.toggle("active", Boolean(tab.active));
    el.classList.toggle("sleeping", Boolean(tab.sleeping));
    el.classList.toggle("loading", Boolean(tab.loading));
    el.classList.toggle("media", Boolean(tab.media));
    el.setAttribute("aria-selected", tab.active ? "true" : "false");

    const title = displayTitle(tab);
    let tooltip = tab.url ? `${title}\n${tab.url}` : title;
    if (tab.media) tooltip += "\nReproduciendo audio o vídeo";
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

  // -------------------------------------------------------------------
  // Marcadores: barra superior
  // -------------------------------------------------------------------

  function renderBookmarksBar() {
    const visible = Boolean(state.bookmarks_bar_visible);
    bookmarksBar.hidden = !visible;
    appEl.classList.toggle("has-bookmarks-bar", visible);

    bookmarksBar.replaceChildren();
    if (!visible) return;

    const shown = state.bookmarks.slice(0, MAX_BAR_ITEMS);
    for (const bookmark of shown) {
      const item = document.createElement("button");
      item.type = "button";
      item.className = "bookmark-item";
      item.title = `${bookmark.title}\n${bookmark.url}`;
      item.setAttribute("aria-label", `Abrir marcador: ${bookmark.title}`);

      const dot = document.createElement("span");
      dot.className = "bookmark-dot";
      dot.setAttribute("aria-hidden", "true");

      const title = document.createElement("span");
      title.className = "bookmark-title";
      title.textContent = bookmark.title || bookmark.url;

      item.append(dot, title);
      item.addEventListener("click", () => {
        send({ type: "open_bookmark", url: bookmark.url });
      });
      bookmarksBar.appendChild(item);
    }

    if (state.bookmarks.length > shown.length) {
      const more = document.createElement("button");
      more.type = "button";
      more.className = "bookmark-item bookmark-more";
      more.textContent = `+${state.bookmarks.length - shown.length}`;
      more.title = "Ver todos los marcadores";
      more.setAttribute("aria-label", "Ver todos los marcadores");
      more.addEventListener("click", () => openOverlay("bookmarks"));
      bookmarksBar.appendChild(more);
    }
  }

  function renderBookmarkButton() {
    bookmarkBtn.disabled = !state.can_bookmark;
    bookmarkBtn.classList.toggle("is-bookmarked", state.bookmarked_current);
    bookmarkBtn.setAttribute("aria-pressed", state.bookmarked_current ? "true" : "false");
    const label = state.bookmarked_current ? "Quitar marcador" : "Añadir marcador";
    if (bookmarkBtn.title !== label) {
      bookmarkBtn.title = label;
      bookmarkBtn.setAttribute("aria-label", label);
    }
  }

  // -------------------------------------------------------------------
  // Overlay: menú de opciones y gestor de marcadores
  // -------------------------------------------------------------------

  function makeSeparator() {
    const sep = document.createElement("div");
    sep.className = "menu-sep";
    sep.setAttribute("role", "separator");
    return sep;
  }

  /**
   * Crea una entrada del menú. `checked` (booleano) la convierte en casilla accesible.
   */
  function makeMenuButton(options) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "menu-item";
    if (options.danger) button.classList.add("is-danger");
    if (options.disabled) button.disabled = true;

    if (typeof options.checked === "boolean") {
      button.setAttribute("role", "menuitemcheckbox");
      button.setAttribute("aria-checked", options.checked ? "true" : "false");
      button.classList.toggle("is-checked", options.checked);
      const check = document.createElement("span");
      check.className = "menu-check";
      check.textContent = "✓";
      check.setAttribute("aria-hidden", "true");
      button.appendChild(check);
    } else {
      button.setAttribute("role", "menuitem");
    }

    const body = document.createElement("span");
    body.className = "menu-item-body";
    const label = document.createElement("span");
    label.className = "menu-item-label";
    label.textContent = options.label;
    body.appendChild(label);
    if (options.hint) {
      const hint = document.createElement("span");
      hint.className = "menu-item-hint";
      hint.textContent = options.hint;
      body.appendChild(hint);
    }
    button.appendChild(body);
    button.addEventListener("click", options.onClick);
    return button;
  }

  function bookmarkCountHint(count) {
    return count === 1 ? "1 marcador guardado" : `${count} marcadores guardados`;
  }

  /** Quita el aviso visible del panel antes de lanzar una acción nueva. */
  function clearPanelNotice() {
    panelNotice = "";
    localNotice = "";
  }

  function renderMenu() {
    const bookmarkLabel = state.bookmarked_current
      ? "Quitar esta página de marcadores"
      : "Añadir esta página a marcadores";

    overlayBody.append(
      makeMenuButton({
        label: "Nueva pestaña",
        onClick: () => {
          closeOverlay();
          send({ type: "new_tab" });
        },
      }),
      makeMenuButton({
        label: bookmarkLabel,
        hint: state.can_bookmark ? undefined : "Solo se pueden marcar páginas http y https",
        disabled: !state.can_bookmark,
        onClick: () => {
          clearPanelNotice();
          send({ type: "toggle_bookmark" });
        },
      }),
      makeSeparator(),
      makeMenuButton({
        label: "Mostrar barra de marcadores",
        checked: state.show_bookmarks_bar,
        onClick: () => {
          clearPanelNotice();
          send({ type: "set_show_bookmarks_bar", value: !state.show_bookmarks_bar });
        },
      }),
      makeMenuButton({
        label: "Mantener multimedia al cambiar de pestaña",
        hint: "Sigue reproduciendo en segundo plano (máximo 2 pestañas).",
        checked: state.keep_media_awake,
        onClick: () => {
          clearPanelNotice();
          send({ type: "set_keep_media_awake", value: !state.keep_media_awake });
        },
      }),
      makeSeparator(),
      makeMenuButton({
        label: "Gestionar marcadores",
        hint: bookmarkCountHint(state.bookmarks.length),
        onClick: () => {
          overlayView = "bookmarks";
          panelNotice = "";
          localNotice = "";
          overlayBody.scrollTop = 0;
          renderOverlay();
        },
      }),
      makeMenuButton({
        label: "Importar marcadores (HTML)…",
        hint: "Archivo exportado de Chrome, Edge, Firefox u Opera.",
        onClick: () => importFile.click(),
      }),
      makeSeparator(),
      makeMenuButton({
        label: "Salir de Cattho",
        danger: true,
        onClick: () => send({ type: "close_window" }),
      }),
    );
  }

  function renderBookmarksPanel() {
    const actions = document.createElement("div");
    actions.className = "panel-actions";

    const importBtn = document.createElement("button");
    importBtn.type = "button";
    importBtn.className = "panel-btn";
    importBtn.textContent = "Importar marcadores (HTML)…";
    importBtn.addEventListener("click", () => importFile.click());
    actions.appendChild(importBtn);

    const toggleCurrentBtn = document.createElement("button");
    toggleCurrentBtn.type = "button";
    toggleCurrentBtn.className = "panel-btn";
    toggleCurrentBtn.textContent = state.bookmarked_current
      ? "Quitar marcador actual"
      : "Marcar página actual";
    toggleCurrentBtn.disabled = !state.can_bookmark;
    toggleCurrentBtn.addEventListener("click", () => send({ type: "toggle_bookmark" }));
    actions.appendChild(toggleCurrentBtn);
    overlayBody.appendChild(actions);

    if (state.bookmarks.length === 0) {
      const hint = document.createElement("p");
      hint.className = "empty-hint";
      hint.textContent =
        "No hay marcadores guardados. Usa la estrella de la barra para añadir la página actual o importa un archivo HTML exportado de tu navegador.";
      overlayBody.appendChild(hint);
      return;
    }

    const shown = state.bookmarks.slice(0, MAX_MANAGER_ITEMS);
    for (const bookmark of shown) {
      const row = document.createElement("div");
      row.className = "bookmark-row";

      const open = document.createElement("button");
      open.type = "button";
      open.className = "bookmark-open";
      open.title = bookmark.url;

      const title = document.createElement("span");
      title.className = "bookmark-row-title";
      title.textContent = bookmark.title || bookmark.url;
      const url = document.createElement("span");
      url.className = "bookmark-row-url";
      url.textContent = bookmark.url;
      open.append(title, url);
      open.addEventListener("click", () => send({ type: "open_bookmark", url: bookmark.url }));

      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "bookmark-remove";
      remove.title = "Eliminar marcador";
      remove.setAttribute(
        "aria-label",
        `Eliminar marcador: ${bookmark.title || bookmark.url}`,
      );
      remove.textContent = "×";
      remove.addEventListener("click", () =>
        send({ type: "remove_bookmark", url: bookmark.url }),
      );

      row.append(open, remove);
      overlayBody.appendChild(row);
    }

    if (state.bookmarks.length > shown.length) {
      const hint = document.createElement("p");
      hint.className = "empty-hint";
      hint.textContent = `Mostrando ${shown.length} de ${state.bookmarks.length} marcadores.`;
      overlayBody.appendChild(hint);
    }
  }

  function renderOverlay() {
    const open = overlayView !== null;
    overlayEl.hidden = !open;
    menuBtn.classList.toggle("is-open", open);
    menuBtn.setAttribute("aria-expanded", open ? "true" : "false");
    if (!open) {
      overlayKey = "";
      renderedOverlayView = null;
      overlayBody.replaceChildren();
      return;
    }

    overlayTitle.textContent = overlayView === "bookmarks" ? "Marcadores" : "Opciones";
    overlayBackBtn.hidden = overlayView !== "bookmarks";

    // Solo se reconstruye el panel cuando cambia algo que el usuario ve en él.
    const notice = localNotice || panelNotice;
    const key = [
      overlayView,
      state.can_bookmark ? 1 : 0,
      state.bookmarked_current ? 1 : 0,
      state.show_bookmarks_bar ? 1 : 0,
      state.keep_media_awake ? 1 : 0,
      bookmarksEpoch,
      notice,
    ].join("|");
    if (key === overlayKey) return;
    overlayKey = key;

    const sameView = renderedOverlayView === overlayView;
    const scrollTop = sameView ? overlayBody.scrollTop : 0;
    renderedOverlayView = overlayView;
    overlayBody.replaceChildren();
    // El aviso se muestra al principio del panel (tanto en el menú como en el gestor).
    if (notice) {
      const banner = document.createElement("p");
      banner.className = "panel-notice";
      banner.setAttribute("role", "status");
      banner.textContent = notice;
      overlayBody.appendChild(banner);
    }
    if (overlayView === "bookmarks") {
      renderBookmarksPanel();
    } else {
      renderMenu();
    }
    overlayBody.scrollTop = scrollTop;
  }

  function openOverlay(view) {
    const wasOpen = overlayView !== null;
    if (!wasOpen) {
      panelNotice = "";
      localNotice = "";
      overlayConfirmed = false;
    }
    overlayView = view;
    renderOverlay();
    if (!wasOpen) {
      send({ type: "set_overlay", open: true });
    }
  }

  function closeOverlay() {
    if (overlayView === null) return;
    overlayView = null;
    overlayConfirmed = false;
    panelNotice = "";
    localNotice = "";
    renderOverlay();
    send({ type: "set_overlay", open: false });
  }

  function showToast(message) {
    if (!message) return;
    toastEl.textContent = message;
    toastEl.hidden = false;
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => {
      toastEl.hidden = true;
    }, TOAST_MS);
  }

  // -------------------------------------------------------------------
  // Punto de entrada desde Rust
  // -------------------------------------------------------------------

  /**
   * Punto de entrada que Rust invoca tras cada cambio de estado.
   * @param {object} snapshot
   */
  function render(snapshot) {
    if (!snapshot || typeof snapshot !== "object") return;

    const previousActiveId = state.active_id;
    const previousBookmarks = state.bookmarks;
    const bookmarksProvided = Array.isArray(snapshot.bookmarks);
    if (bookmarksProvided) bookmarksEpoch += 1;

    state = {
      tabs: Array.isArray(snapshot.tabs) ? snapshot.tabs : [],
      active_id: snapshot.active_id ?? null,
      url: typeof snapshot.url === "string" ? snapshot.url : "",
      title: typeof snapshot.title === "string" ? snapshot.title : "",
      can_back: Boolean(snapshot.can_back),
      can_forward: Boolean(snapshot.can_forward),
      loading: Boolean(snapshot.loading),
      maximized: Boolean(snapshot.maximized),
      bookmarks: bookmarksProvided ? snapshot.bookmarks : previousBookmarks,
      bookmarks_bar_visible: Boolean(snapshot.bookmarks_bar_visible),
      bookmarked_current: Boolean(snapshot.bookmarked_current),
      can_bookmark: Boolean(snapshot.can_bookmark),
      show_bookmarks_bar: Boolean(snapshot.show_bookmarks_bar),
      keep_media_awake: Boolean(snapshot.keep_media_awake),
      overlay_open: Boolean(snapshot.overlay_open),
      notice: typeof snapshot.notice === "string" ? snapshot.notice : "",
      notice_id: typeof snapshot.notice_id === "number" ? snapshot.notice_id : 0,
    };

    // Sincroniza el cierre del overlay cuando lo decide Rust (p. ej. al abrir un marcador).
    // Solo cerramos si Rust ya había confirmado la expansión (`overlayConfirmed`): así un
    // snapshot antiguo con `overlay_open: false` no cierra el panel recién abierto.
    if (state.overlay_open) {
      if (overlayView !== null) overlayConfirmed = true;
    } else if (overlayView !== null && overlayConfirmed) {
      overlayView = null;
      overlayConfirmed = false;
      panelNotice = "";
      localNotice = "";
    }

    // Avisos de Rust: se muestran en el panel si está abierto o como toast si está cerrado.
    if (state.notice_id !== 0 && state.notice_id !== seenNoticeId) {
      seenNoticeId = state.notice_id;
      panelNotice = state.notice;
      localNotice = "";
      if (overlayView === null) showToast(state.notice);
    }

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

    renderBookmarkButton();

    // La barra de marcadores solo se reconstruye cuando cambia la lista o su visibilidad.
    if (bookmarksProvided || state.bookmarks_bar_visible !== lastBarVisible) {
      lastBarVisible = state.bookmarks_bar_visible;
      renderBookmarksBar();
    }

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

    renderOverlay();

    document.title = state.title ? `${state.title} · Cattho` : "Cattho";
  }

  // -------------------------------------------------------------------
  // Pestañas: eventos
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
  // Navegación y herramientas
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
  bookmarkBtn.addEventListener("click", () => send({ type: "toggle_bookmark" }));

  menuBtn.addEventListener("click", () => {
    if (overlayView === "menu") {
      closeOverlay();
    } else {
      openOverlay("menu");
    }
  });

  overlayBackdrop.addEventListener("click", closeOverlay);
  overlayCloseBtn.addEventListener("click", () => closeOverlay());
  overlayBackBtn.addEventListener("click", () => {
    if (overlayView !== "bookmarks") return;
    overlayView = "menu";
    panelNotice = "";
    localNotice = "";
    overlayBody.scrollTop = 0;
    renderOverlay();
  });

  // Importación: se lee el archivo elegido y se envía el HTML a Rust para parsearlo.
  importFile.addEventListener("change", async () => {
    const file = importFile.files && importFile.files[0];
    importFile.value = "";
    if (!file || overlayView === null) return;

    if (file.size > MAX_IMPORT_BYTES) {
      localNotice = "El archivo supera el máximo de 8 MB.";
      overlayView = "bookmarks";
      overlayBody.scrollTop = 0;
      renderOverlay();
      return;
    }

    try {
      const html = await file.text();
      if (overlayView === null) return;
      localNotice = "";
      panelNotice = "";
      overlayView = "bookmarks";
      overlayBody.scrollTop = 0;
      renderOverlay();
      send({ type: "import_bookmarks", html });
    } catch (_error) {
      localNotice = "No se pudo leer el archivo.";
      overlayView = "bookmarks";
      overlayBody.scrollTop = 0;
      renderOverlay();
    }
  });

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
    if (event.key !== "Escape") return;
    if (overlayView !== null) {
      event.preventDefault();
      closeOverlay();
      return;
    }
    if (document.activeElement === urlInput) {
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
