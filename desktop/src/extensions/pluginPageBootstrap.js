// Runs first in a plugin page's frame, before any of the page's own code.
// The host appends the call: (channel, { language, locale, theme, data, context, storage, ... }).
//
// The page may use the network (see pluginPageDocument.ts). What it must not
// get is the app: on Windows, wry injects Tauri's `ipc`, `isTauri` and
// `__TAURI_INTERNALS__` into every child frame as properties that cannot be
// removed, so their presence proves nothing. What would carry a command is the
// transport: `chrome.webview`, removed here (if it cannot be, the page never
// runs), and `http://ipc.localhost`, which the page's CSP does not allow. A
// child frame the page creates is a fresh realm where this script never ran:
// what refuses a command from there is Tauri's origin check on the native side
// (no capability names a remote origin).
(function (channel, initial) {
  "use strict";
  var own = document.currentScript;
  if (own) own.remove();
  // The page's code runs after this and may replace any built-in it can reach,
  // including setters on Object.prototype or global Promise/Map. Capture what
  // the bridge relies on now, and keep separate tokens for page->host (`out`)
  // and host->page (`in`) so page code listening to `message` events can never
  // learn the outgoing token and forge `gesture: true` calls.
  var outChannel = typeof channel === "string" ? channel : channel.out;
  var inChannel = typeof channel === "string" ? channel : channel.in;
  var define = Object.defineProperty;
  var now = Date.now;
  var PromiseCtor = Promise;
  var MapCtor = Map;
  var mapGet = Map.prototype.get;
  var mapSet = Map.prototype.set;
  var mapDelete = Map.prototype.delete;
  // frame -> the host's shell frame -> the app
  var host = window.parent.parent;
  var post = function (message) {
    // Defined, not assigned: an assignment would run a "channel" setter the
    // page put on Object.prototype. The descriptor has no prototype either, or
    // a "writable" getter put there would be read with the channel as `this.value`.
    define(message, "channel", { __proto__: null, value: outChannel, enumerable: true });
    host.postMessage(message, "*");
  };
  var hide = function (target, key) {
    try {
      Object.defineProperty(target, key, { value: undefined, writable: false, configurable: false });
    } catch (error) {
      /* Verified below. */
    }
  };
  ["__TAURI_INTERNALS__", "__TAURI__", "ipc", "isTauri", "webkit"].forEach(function (key) {
    hide(window, key);
  });
  if (window.chrome && window.chrome.webview !== undefined) hide(window.chrome, "webview");
  if (window.chrome && window.chrome.webview !== undefined) hide(window, "chrome");
  if (window.chrome && window.chrome.webview !== undefined) {
    post({ type: "error", message: "isolation" });
    window.stop();
    throw new Error("Native IPC isolation failed");
  }

  // Errors the page runs into reach the host: a preview rendered for the agent
  // that wrote the page reports them with its screenshot.
  var report = function (text) {
    try {
      post({ type: "console", text: String(text).slice(0, 2000) });
    } catch (error) {
      /* Reporting never breaks the page. */
    }
  };
  var consoleError = console.error;
  console.error = function () {
    report(Array.prototype.map.call(arguments, function (item) {
      return item && item.stack ? item.stack : String(item);
    }).join(" "));
    return consoleError.apply(console, arguments);
  };
  window.addEventListener("error", function (event) {
    var target = event.target;
    if (target && target !== window && (target.src || target.href)) report("Failed to load " + (target.src || target.href));
    else report((event.message || "Error") + (event.filename ? " (" + event.filename + ":" + event.lineno + ")" : ""));
  }, true);
  window.addEventListener("unhandledrejection", function (event) {
    var reason = event.reason;
    report("Unhandled rejection: " + (reason && reason.message ? reason.message : String(reason)));
  });

  // A task proposal must follow the user's own click or key press in this
  // page. Synthetic events are not trusted, and these listeners run before any
  // the page adds, so it can neither fake nor hide them.
  var GESTURE_MS = 5000;
  var gestureAt = -Infinity;
  ["pointerdown", "keydown", "click"].forEach(function (type) {
    window.addEventListener(type, function (event) {
      if (event.isTrusted) gestureAt = now();
    }, true);
  });

  var state = { language: initial.language, locale: initial.locale || initial.language, theme: initial.theme, data: initial.data, files: initial.files || {}, context: initial.context || null, session: initial.session || null };
  var resolve = function (reference) {
    var parts = String(initial.page || "").split("/").slice(0, -1);
    String(reference).split("/").forEach(function (part) {
      if (part === "..") parts.pop();
      else if (part && part !== ".") parts.push(part);
    });
    return parts.join("/");
  };
  var listeners = { data: [], theme: [], tasks: [], context: [], session: [], event: [] };
  var pending = new MapCtor();
  var sequence = 0;
  var applyTheme = function (theme) {
    var root = document.documentElement;
    if (!root || !theme) return;
    root.dataset.theme = theme.mode;
    root.style.colorScheme = theme.mode;
    Object.keys(theme.colors || {}).forEach(function (name) {
      root.style.setProperty("--somniq-" + name, theme.colors[name]);
    });
    if (theme.font) root.style.setProperty("--somniq-font", theme.font);
  };
  var emit = function (kind, value) {
    listeners[kind].slice().forEach(function (listener) {
      try {
        listener(value);
      } catch (error) {
        setTimeout(function () {
          throw error;
        });
      }
    });
  };
  var subscribe = function (kind, listener) {
    if (typeof listener !== "function") throw new TypeError("A listener must be a function");
    listeners[kind].push(listener);
    return function () {
      var index = listeners[kind].indexOf(listener);
      if (index >= 0) listeners[kind].splice(index, 1);
    };
  };
  var call = function (method, args) {
    // Read before the promise: the page cannot run code in between.
    var gesture = now() - gestureAt <= GESTURE_MS;
    if (gesture && (method === "ask" || method === "task")) gestureAt = -Infinity;
    return new PromiseCtor(function (resolve, reject) {
      var id = ++sequence;
      // Only a data call answers with the panel's data.
      mapSet.call(pending, id, { resolve: resolve, reject: reject, data: method === "data" || method === "set" });
      post({ type: "call", id: id, method: method, args: args, gesture: gesture });
    });
  };
  window.addEventListener("message", function (event) {
    var message = event.data;
    if (event.source !== host || !message || message.channel !== inChannel) return;
    if (message.type === "result") {
      var task = mapGet.call(pending, message.id);
      if (!task) return;
      mapDelete.call(pending, message.id);
      if (message.ok) {
        if (task.data) state.data = message.value;
        task.resolve(message.value);
      } else task.reject(new Error(String(message.error)));
    } else if (message.type === "data") {
      state.data = message.data;
      emit("data", message.data);
    } else if (message.type === "tasks") {
      emit("tasks", message.tasks);
    } else if (message.type === "context") {
      state.context = message.context;
      emit("context", message.context);
    } else if (message.type === "session") {
      state.session = message.session;
      emit("session", message.session);
    } else if (message.type === "event") {
      emit("event", { name: message.name, data: message.data });
    } else if (message.type === "theme") {
      state.theme = message.theme;
      applyTheme(message.theme);
      emit("theme", message.theme);
    }
  });
  applyTheme(state.theme);

  // A frame without an origin has no storage of its own. `localStorage` here
  // is kept by the host for this panel and survives reloads; `sessionStorage`
  // lasts as long as the page. Both behave like the browser's.
  var STORAGE_LIMIT = 1048576;
  var makeStorage = function (initialEntries, persist) {
    var entries = new Map();
    Object.keys(initialEntries || {}).forEach(function (key) {
      entries.set(String(key), String(initialEntries[key]));
    });
    var size = function () {
      var total = 0;
      entries.forEach(function (value, key) { total += key.length + value.length; });
      return total;
    };
    var save = function () {
      if (!persist) return;
      var snapshot = {};
      entries.forEach(function (value, key) { snapshot[key] = value; });
      post({ type: "storage", entries: snapshot });
    };
    var storage = {
      getItem: function (key) { key = String(key); return entries.has(key) ? entries.get(key) : null; },
      setItem: function (key, value) {
        key = String(key); value = String(value);
        var before = entries.get(key);
        entries.set(key, value);
        if (size() > STORAGE_LIMIT) {
          if (before === undefined) entries.delete(key); else entries.set(key, before);
          throw new DOMException("localStorage of a plugin page holds up to 1 MiB", "QuotaExceededError");
        }
        save();
      },
      removeItem: function (key) { if (entries.delete(String(key))) save(); },
      clear: function () { if (entries.size) { entries.clear(); save(); } },
      key: function (index) { var keys = Array.from(entries.keys()); return index >= 0 && index < keys.length ? keys[index] : null; },
    };
    define(storage, "length", { get: function () { return entries.size; } });
    return storage;
  };
  [["localStorage", makeStorage(initial.storage, true)], ["sessionStorage", makeStorage(null, false)]].forEach(function (pair) {
    try {
      define(window, pair[0], { value: pair[1], configurable: true });
    } catch (error) {
      /* The browser's own storage stays; it throws in a frame without an origin. */
    }
  });

  Object.defineProperty(window, "somniq", {
    value: Object.freeze({
      /** { language, locale, theme, data }: what the page starts with. `language` is "en" or
       * "cn" for pages written before Spanish; `locale` is the app's UI language ("en", "cn", "es"). */
      ready: function () {
        return Promise.resolve({ language: state.language, locale: state.locale, theme: state.theme, data: state.data, context: state.context });
      },
      /** Where the page is: { panel, region: { kind, width, height, resizable }, hostDraws }. */
      context: function () {
        return state.context;
      },
      /** Called when the page's region changes size or kind. */
      onContext: function (listener) {
        return subscribe("context", listener);
      },
      /** Re-read every declared widget's value. */
      data: function () {
        return call("data");
      },
      /** Save one declared widget's value; rejects with the reason it was refused. */
      set: function (widget, value) {
        return call("set", { widget: String(widget), value: value });
      },
      /** Called when the agent, or another view, changed the data. */
      onData: function (listener) {
        return subscribe("data", listener);
      },
      onTheme: function (listener) {
        return subscribe("theme", listener);
      },
      /**
       * Propose a background work task: { title, prompt, reportTo? }. The app
       * shows it to the user, who creates it, starts it or declines; the page
       * never creates one itself. `reportTo` names a widget of this panel the
       * task writes its conclusion into when it finishes. Resolves to
       * { status: "started" | "created" | "declined", taskId? }. Only
       * within a few seconds of the user's click or key press in this page.
       */
      task: function (spec) {
        spec = spec || {};
        return call("task", {
          title: String(spec.title == null ? "" : spec.title),
          prompt: String(spec.prompt == null ? "" : spec.prompt),
          reportTo: spec.reportTo == null ? null : String(spec.reportTo),
        });
      },
      /**
       * The tasks this page proposed, newest first, as the task board records
       * them: { taskId, title, status, state: "todo" | "active" | "waiting" | "ready" |
       * "done" | "failed" | "canceled", phase?, review?, result?, error? }.
       * `result` carries the run's closing summary, changed files and
       * deliverables; `review` the independent Reviewer's verdict.
       */
      tasks: function () {
        return call("tasks");
      },
      /** Called with the whole list whenever one of this page's tasks changes. */
      onTasks: function (listener) {
        return subscribe("tasks", listener);
      },
      /**
       * Run MCP tools of this package that the panel lists in "tools",
       * directly, with no conversation. tool(name, args?) resolves to
       * { text, structured }; tool([{ tool, arguments? }, ...]) makes the
       * calls one after another as one run and resolves to
       * [{ tool, text, structured }], so a click that starts several steps is
       * one click however long the first step takes. Rejects with the failing
       * tool's error, and stops there. Without the user's click or key press
       * in this page in the last few seconds, only tools declared with
       * "auto": true run.
       */
      tool: function (name, args) {
        if (Array.isArray(name)) {
          return call("tool", {
            calls: name.map(function (step) {
              step = step || {};
              return { tool: String(step.tool), arguments: step.arguments == null ? null : step.arguments };
            }),
          });
        }
        return call("tool", { calls: [{ tool: String(name), arguments: args == null ? null : args }], single: true });
      },
      /** Stop this page's tool runs that are still going; each rejects as stopped. */
      stopTools: function () {
        return call("stopTools");
      },
      /** Put text in the Chat composer; the user sends it. Resolves when it is
       * there, rejects with the reason when it is not (it must follow the
       * user's click or key press in this page). */
      prompt: function (text) {
        return call("prompt", { text: String(text) });
      },
      /**
       * Ask the current conversation (panel "chat": { "ask": true }): after
       * the user's click in this page, sends the text as a turn marked with
       * this plugin and resolves when it ends, to { sessionId, status: "done" |
       * "failed" | "stopped", reply, error? }. Rejects when the conversation is
       * busy or the click is missing.
       */
      ask: function (text) {
        return call("ask", { text: String(text) });
      },
      /**
       * The current conversation (panel "chat": { "session": true }):
       * { id, title, running, plan: [{ content, status }], lastReply, turns }, or null.
       */
      session: function () {
        return call("session");
      },
      /** Called when the conversation changes: another session, a turn starting or ending, the plan. */
      onSession: function (listener) {
        return subscribe("session", listener);
      },
      /**
       * Post an update for the conversation (panel "chat": { "events": true }):
       * { text, title?, data? }. The user sees it above the composer; the next
       * turn receives it as data. Resolves to the stored update.
       */
      notify: function (update) {
        update = update || {};
        return call("notify", {
          text: String(update.text == null ? "" : update.text),
          title: update.title == null ? null : String(update.title),
          data: update.data == null ? null : update.data,
        });
      },
      /** Called with { name, data } when the agent sends this page an event (PluginPanel send). */
      onEvent: function (listener) {
        return subscribe("event", listener);
      },
      /** A file of the package (an image, a font, data), by path relative to the page, as a data: URL. */
      asset: function (path) {
        var file = state.files[resolve(path)];
        if (!file) throw new Error("No such package file: " + path);
        return "data:" + file.mime + ";base64," + file.data;
      },
      /** A text file of the package (JSON, CSV, Markdown…), by path relative to the page. */
      text: function (path) {
        var file = state.files[resolve(path)];
        if (!file) throw new Error("No such package file: " + path);
        var binary = atob(file.data), bytes = new Uint8Array(binary.length);
        for (var i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
        return new TextDecoder().decode(bytes);
      },
      /** Open a project-relative file beside the chat. Rejects with the reason when it cannot. */
      openFile: function (path) {
        return call("openFile", { path: String(path) });
      },
      /** Open another nav.page panel of this package. Rejects with the reason when it cannot. */
      openPanel: function (id) {
        return call("openPanel", { panel: String(id) });
      },
      /** Ask for this many CSS pixels of height. Resolves to the height given,
       * or rejects with the reason when the region is not sized by its page
       * (context().region.resizable). */
      resize: function (height) {
        return call("resize", { height: Number(height) });
      },
    }),
  });
})
