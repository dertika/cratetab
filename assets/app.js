/* Crate Tab – Browser-Logik
 *
 * Kein Framework, nur ein paar kleine Bausteine:
 *   1. Inaktivität: Kiosk-Seiten springen nach einiger Zeit zur Startseite zurück
 *   2. Suche und Buchstabenfilter auf der Startseite
 *   3. USB-Barcodescanner (verhält sich wie eine Tastatur, endet mit Enter)
 *   4. Kamera-Scanner (BarcodeDetector oder lokal ausgeliefertes zxing)
 *   5. Ziffernblock für Touchscreens
 *   6. Kleinkram: Rückgängig-Knopf ausblenden, Bestätigungsdialoge, Auto-Submit
 *   7. Kaufbestätigung mit „Katsching“ (Sound per Web Audio, ohne Audiodatei)
 *
 * Wegen der Content-Security-Policy gibt es kein Inline-JavaScript im HTML;
 * Texte und Einstellungen kommen über data-Attribute am <body>.
 */
(function () {
  "use strict";

  var body = document.body;

  // Eingebetteter Kiosk (z. B. in Home Assistant): Viele Browser speichern im
  // iframe keine Cookies. Dann reicht der Server die PIN-Sitzung als
  // data-kiosk-session herein, und wir hängen sie an Links, Formulare und
  // htmx-Anfragen (als ?k= bzw. Header X-Kiosk-Session).
  var kioskSession = body.dataset.kioskSession || "";
  function withSession(url) {
    if (!kioskSession || !url || url.charAt(0) !== "/" || url.charAt(1) === "/") return url;
    if (!(url === "/" || url.indexOf("/u/") === 0)) return url;
    if (/[?&]k=/.test(url)) return url;
    return url + (url.indexOf("?") === -1 ? "?" : "&") + "k=" + encodeURIComponent(kioskSession);
  }
  if (kioskSession) {
    document.querySelectorAll("a[href]").forEach(function (a) {
      a.setAttribute("href", withSession(a.getAttribute("href")));
    });
    document.querySelectorAll("form[action]").forEach(function (f) {
      f.setAttribute("action", withSession(f.getAttribute("action")));
    });
    document.addEventListener("htmx:configRequest", function (e) {
      e.detail.headers["X-Kiosk-Session"] = kioskSession;
    });
  }

  /** Kurze Meldung unten am Bildschirm anzeigen. */
  function toast(text) {
    var el = document.getElementById("toast");
    if (!el || !text) return;
    el.textContent = text;
    el.hidden = false;
    clearTimeout(toast.timer);
    toast.timer = setTimeout(function () { el.hidden = true; }, 4000);
  }

  /** Der erste sichtbare Ziffernblock (eingeklappte zählen nicht). */
  function visibleKeypad() {
    var pads = document.querySelectorAll(".keypad");
    for (var i = 0; i < pads.length; i++) {
      var pad = pads[i];
      if (pad.closest("details:not([open])")) continue;
      if (pad.getClientRects().length > 0) return pad;
    }
    return null;
  }

  /** Ist gerade ein Eingabefeld fokussiert? */
  function isTyping() {
    var el = document.activeElement;
    if (!el) return false;
    var tag = el.tagName;
    return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el.isContentEditable;
  }

  // -------------------------------------------------------------------------
  // 1. Inaktivität
  // -------------------------------------------------------------------------
  var idleSeconds = parseInt(body.dataset.idleTimeout || "0", 10);
  if (idleSeconds > 0) {
    var idleTimer;
    var resetIdle = function () {
      clearTimeout(idleTimer);
      idleTimer = setTimeout(function () {
        if (location.pathname === "/") {
          // Startseite: nur Suche zurücksetzen
          var search = document.getElementById("user-filter");
          if (search && search.value) { search.value = ""; applyFilter(); }
          resetIdle();
        } else {
          location.href = withSession("/");
        }
      }, idleSeconds * 1000);
    };
    ["pointerdown", "keydown", "touchstart", "scroll", "input"].forEach(function (ev) {
      document.addEventListener(ev, resetIdle, { passive: true });
    });
    document.addEventListener("htmx:afterRequest", resetIdle);
    resetIdle();
  }

  // -------------------------------------------------------------------------
  // 2. Suche und Buchstabenfilter
  // -------------------------------------------------------------------------
  var activeLetter = "";

  function applyFilter() {
    document.querySelectorAll("[data-filter]").forEach(function (input) {
      var container = document.querySelector(input.dataset.filter);
      if (!container) return;
      var q = input.value.trim().toLowerCase();
      var visible = 0;
      container.querySelectorAll("[data-name]").forEach(function (item) {
        var matchText = !q || item.dataset.name.indexOf(q) !== -1;
        var matchLetter = !activeLetter || item.dataset.letter === activeLetter;
        var show = matchText && matchLetter;
        item.hidden = !show;
        if (show) visible++;
      });
      var empty = document.getElementById("user-filter-empty");
      if (empty) empty.hidden = visible > 0 || !container.querySelector("[data-name]");
    });
  }

  document.querySelectorAll("[data-filter]").forEach(function (input) {
    input.addEventListener("input", applyFilter);
  });

  document.querySelectorAll("[data-letter-filter] .letter").forEach(function (btn) {
    btn.addEventListener("click", function () {
      activeLetter = btn.dataset.letter;
      btn.parentElement.querySelectorAll(".letter").forEach(function (b) {
        b.classList.toggle("active", b === btn);
      });
      applyFilter();
    });
  });

  // -------------------------------------------------------------------------
  // 3. + 4. Barcodes
  // -------------------------------------------------------------------------

  /** Verarbeitet einen gescannten Code, egal ob USB-Scanner oder Kamera. */
  function handleCode(code, appendTarget) {
    code = (code || "").trim();
    if (!code) return;

    // Admin: Code in ein Textfeld anhängen (Barcodes eines Artikels)
    var target = appendTarget || document.querySelector("[data-scan-append]");
    if (target) {
      var lines = target.value.split(/\r?\n/).map(function (l) { return l.trim(); }).filter(Boolean);
      if (lines.indexOf(code) === -1) lines.push(code);
      target.value = lines.join("\n");
      return;
    }

    // Kiosk-Benutzerseite: Kauf per Barcode
    var url = body.dataset.scanUrl;
    if (url && window.htmx) {
      window.htmx.ajax("POST", url, { target: "#status", swap: "outerHTML", values: { code: code } });
      return;
    }

    // Startseite: erst Benutzer wählen
    toast(body.dataset.scanHint);
  }

  // USB-Scanner: tippt sehr schnell (wenige ms pro Zeichen) und schickt Enter.
  // Wir sammeln schnelle Tastendrücke und werten sie bei Enter aus – aber nur,
  // wenn gerade kein Eingabefeld fokussiert ist (sonst tippt dort ein Mensch).
  var scanBuffer = "";
  var lastKeyTime = 0;
  var MAX_GAP_MS = 60;      // Abstand zwischen Zeichen eines Scanners
  var MIN_LENGTH = 4;       // kürzere Eingaben sind sicher kein Barcode

  document.addEventListener("keydown", function (e) {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    if (isTyping()) return;
    if (visibleKeypad()) return; // sichtbarer Ziffernblock bekommt die Tasten, siehe unten
    var now = Date.now();
    if (now - lastKeyTime > MAX_GAP_MS) scanBuffer = "";
    lastKeyTime = now;

    if (e.key === "Enter") {
      if (scanBuffer.length >= MIN_LENGTH) {
        e.preventDefault();
        handleCode(scanBuffer);
      }
      scanBuffer = "";
    } else if (e.key.length === 1) {
      scanBuffer += e.key;
    }
  });

  // Kamera-Scanner
  var ZXING_URL = "/static/vendor/zxing-browser.min.js";
  var zxingLoading = null;

  function loadZxing() {
    if (window.ZXingBrowser) return Promise.resolve(window.ZXingBrowser);
    if (!zxingLoading) {
      zxingLoading = new Promise(function (resolve, reject) {
        var s = document.createElement("script");
        s.src = ZXING_URL;
        s.onload = function () { resolve(window.ZXingBrowser); };
        s.onerror = reject;
        document.head.appendChild(s);
      });
    }
    return zxingLoading;
  }

  /** Prüft, ob der native BarcodeDetector EAN-Codes kann (Chrome/Android). */
  function nativeDetector() {
    if (!("BarcodeDetector" in window)) return Promise.resolve(null);
    return window.BarcodeDetector.getSupportedFormats().then(function (formats) {
      var wanted = ["ean_13", "ean_8", "upc_a", "upc_e", "code_128", "code_39"].filter(function (f) {
        return formats.indexOf(f) !== -1;
      });
      if (wanted.indexOf("ean_13") === -1) return null;
      return new window.BarcodeDetector({ formats: wanted });
    }).catch(function () { return null; });
  }

  function openCamera(appendTarget) {
    if (!window.isSecureContext || !navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
      toast(body.dataset.cameraInsecure);
      return;
    }

    var overlay = document.createElement("div");
    overlay.className = "camera-overlay";
    var title = document.createElement("p");
    title.className = "camera-msg";
    title.textContent = body.dataset.cameraTitle;
    var frame = document.createElement("div");
    frame.className = "camera-frame";
    var video = document.createElement("video");
    video.setAttribute("playsinline", "");
    video.muted = true;
    frame.appendChild(video);
    var close = document.createElement("button");
    close.type = "button";
    close.className = "btn btn-secondary";
    close.textContent = body.dataset.cameraClose;
    overlay.appendChild(title);
    overlay.appendChild(frame);
    overlay.appendChild(close);
    document.body.appendChild(overlay);

    var stream = null;
    var zxingControls = null;
    var stopped = false;

    function stop() {
      if (stopped) return;
      stopped = true;
      if (zxingControls) zxingControls.stop();
      if (stream) stream.getTracks().forEach(function (t) { t.stop(); });
      overlay.remove();
    }
    function found(code) {
      if (stopped) return;
      if (navigator.vibrate) navigator.vibrate(80);
      stop();
      handleCode(code, appendTarget);
    }
    function fail() {
      stop();
      toast(body.dataset.cameraUnavailable);
    }
    close.addEventListener("click", stop);

    var constraints = { video: { facingMode: { ideal: "environment" } }, audio: false };

    nativeDetector().then(function (detector) {
      if (detector) {
        // Variante 1: eingebauter BarcodeDetector
        return navigator.mediaDevices.getUserMedia(constraints).then(function (s) {
          stream = s;
          video.srcObject = s;
          return video.play();
        }).then(function () {
          var tick = function () {
            if (stopped) return;
            detector.detect(video).then(function (codes) {
              if (codes.length) found(codes[0].rawValue);
              else setTimeout(tick, 120);
            }).catch(function () { setTimeout(tick, 250); });
          };
          tick();
        });
      }
      // Variante 2: zxing (lokal ausgeliefert, nur bei Bedarf geladen)
      return loadZxing().then(function (ZX) {
        var reader = new ZX.BrowserMultiFormatOneDReader();
        return reader.decodeFromConstraints(constraints, video, function (result) {
          if (result) found(result.getText());
        }).then(function (controls) {
          zxingControls = controls;
          if (stopped) controls.stop();
        });
      });
    }).catch(fail);
  }

  document.addEventListener("click", function (e) {
    var btn = e.target.closest("[data-camera-scan]");
    if (!btn) return;
    e.preventDefault();
    var target = btn.dataset.scanTarget ? document.querySelector(btn.dataset.scanTarget) : null;
    openCamera(target);
  });

  // -------------------------------------------------------------------------
  // 5. Ziffernblock
  // -------------------------------------------------------------------------
  function keypadInput(key, input) {
    if (!input) return;
    var max = parseInt(input.getAttribute("maxlength") || "12", 10);
    if (key === "back") input.value = input.value.slice(0, -1);
    else if (key === "clear") input.value = "";
    else if (input.value.length < max) input.value += key;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }

  document.addEventListener("click", function (e) {
    var key = e.target.closest(".keypad .key");
    if (!key) return;
    var pad = key.closest(".keypad");
    keypadInput(key.dataset.key, document.getElementById(pad.dataset.keypadFor));
  });

  // Ist ein Ziffernblock sichtbar, gehen Tastendrücke ins zugehörige Feld,
  // auch wenn es nicht fokussiert ist (z. B. Kiosk mit USB-Ziffernblock).
  document.addEventListener("keydown", function (e) {
    if (isTyping() || e.ctrlKey || e.altKey || e.metaKey) return;
    var pad = visibleKeypad();
    if (!pad) return;
    var input = document.getElementById(pad.dataset.keypadFor);
    if (!input) return;
    if (/^[0-9]$/.test(e.key)) { keypadInput(e.key, input); e.preventDefault(); }
    else if (e.key === "Backspace") { keypadInput("back", input); e.preventDefault(); }
    else if (e.key === "Enter" && input.form) { input.form.requestSubmit(); e.preventDefault(); }
  });

  // Mehrere Felder an einem Ziffernblock (z. B. „PIN“ und „PIN wiederholen“):
  // Das zuletzt angetippte Feld ist das Ziel und wird hervorgehoben.
  function selectKeypadField(input) {
    var form = input.form;
    var pad = form && form.querySelector(".keypad");
    if (!pad) return;
    pad.dataset.keypadFor = input.id;
    form.querySelectorAll("[data-keypad-field]").forEach(function (f) {
      f.classList.toggle("keypad-target", f === input);
    });
  }
  document.querySelectorAll("[data-keypad-field]").forEach(function (input) {
    input.addEventListener("focus", function () { selectKeypadField(input); });
    input.addEventListener("click", function () { selectKeypadField(input); });
    var pad = input.form && input.form.querySelector(".keypad");
    if (pad && pad.dataset.keypadFor === input.id) input.classList.add("keypad-target");
  });

  // PIN-Felder nehmen nur Ziffern an (auch bei Eingabe über die Tastatur)
  document.addEventListener("input", function (e) {
    var input = e.target;
    if (input.matches && input.matches("[data-digits-only]")) {
      var digits = input.value.replace(/\D+/g, "");
      if (digits !== input.value) input.value = digits;
    }
  });

  // -------------------------------------------------------------------------
  // 6. Kleinkram
  // -------------------------------------------------------------------------

  // „Rückgängig“-Knopf nach Ablauf der Frist ausblenden
  function armExpiry(root) {
    (root || document).querySelectorAll("[data-expires-in]").forEach(function (el) {
      var secs = parseInt(el.dataset.expiresIn, 10);
      setTimeout(function () { el.remove(); }, secs * 1000);
    });
  }
  armExpiry();
  document.addEventListener("htmx:afterSwap", function (e) {
    armExpiry(e.detail.target && e.detail.target.parentElement);
  });

  // Freien Betrag nach erfolgreicher Aufladung leeren
  document.addEventListener("htmx:afterRequest", function (e) {
    var form = e.detail.elt;
    if (form && form.matches && form.matches("form[data-reset-on-success]") && e.detail.successful) {
      form.reset();
      var details = form.closest("details");
      if (details) details.open = false;
    }
  });

  // Bestätigung vor kritischen Formularen: <form data-confirm="Wirklich?">
  document.addEventListener("submit", function (e) {
    var form = e.target;
    if (form.dataset && form.dataset.confirm && !window.confirm(form.dataset.confirm)) {
      e.preventDefault();
    }
  }, true);

  // Auswahlfelder, die sofort absenden (z. B. Jahr in der Statistik)
  document.querySelectorAll("select[data-autosubmit]").forEach(function (sel) {
    sel.addEventListener("change", function () { sel.form.submit(); });
  });

  // -------------------------------------------------------------------------
  // 7. Kaufbestätigung und Kassensound
  // -------------------------------------------------------------------------

  // Browser erlauben Ton erst nach einer Berührung. Den AudioContext legen wir
  // deshalb bei der ersten Eingabe an, dann klingt es auch nach einem Kamera-Scan.
  var audioCtx = null;
  function audio() {
    var AC = window.AudioContext || window.webkitAudioContext;
    if (!AC) return null;
    if (!audioCtx) audioCtx = new AC();
    if (audioCtx.state === "suspended") audioCtx.resume();
    return audioCtx;
  }
  ["pointerdown", "keydown"].forEach(function (ev) {
    document.addEventListener(ev, function unlock() {
      if (document.querySelector("[data-scan-url]")) audio();
      document.removeEventListener(ev, unlock, true);
    }, true);
  });

  /** Kurzes Rauschen (die Mechanik der Kasse). */
  function noiseBurst(ac, out, t, dur, freq, gain) {
    var len = Math.ceil(ac.sampleRate * dur);
    var buf = ac.createBuffer(1, len, ac.sampleRate);
    var data = buf.getChannelData(0);
    for (var i = 0; i < len; i++) data[i] = (Math.random() * 2 - 1) * Math.pow(1 - i / len, 3);
    var src = ac.createBufferSource();
    src.buffer = buf;
    var bp = ac.createBiquadFilter();
    bp.type = "bandpass";
    bp.frequency.value = freq;
    bp.Q.value = 1.2;
    var g = ac.createGain();
    g.gain.value = gain;
    src.connect(bp); bp.connect(g); g.connect(out);
    src.start(t);
  }

  /** Ein glockenartiger Ton aus mehreren Teiltönen. */
  function bell(ac, out, t, base, gain, decay) {
    [[1, 1], [2.76, 0.5], [5.4, 0.25], [8.93, 0.12]].forEach(function (p) {
      var o = ac.createOscillator();
      o.type = "sine";
      o.frequency.value = base * p[0];
      var g = ac.createGain();
      g.gain.setValueAtTime(0.0001, t);
      g.gain.exponentialRampToValueAtTime(gain * p[1], t + 0.004);
      g.gain.exponentialRampToValueAtTime(0.0001, t + decay / p[0] * 1.5);
      o.connect(g); g.connect(out);
      o.start(t);
      o.stop(t + decay * 1.6);
    });
  }

  /** „Ka-tsching!“: Schublade klackt, Glocke klingelt, Münzen klimpern. */
  function katsching() {
    var ac = audio();
    if (!ac) return;
    var t = ac.currentTime + 0.02;
    var out = ac.createGain();
    out.gain.value = 0.6;
    out.connect(ac.destination);

    // „Ka“: zwei kurze mechanische Klacks
    noiseBurst(ac, out, t, 0.05, 1800, 1.2);
    noiseBurst(ac, out, t + 0.055, 0.07, 900, 1.0);

    // „Tsching“: helle Glocke, leicht verstimmt doppelt angeschlagen
    bell(ac, out, t + 0.11, 1568, 0.35, 1.1);
    bell(ac, out, t + 0.12, 2093, 0.28, 1.0);
    noiseBurst(ac, out, t + 0.11, 0.25, 7000, 0.35);

    // Münzen
    for (var i = 0; i < 5; i++) {
      bell(ac, out, t + 0.28 + i * 0.06 + Math.random() * 0.03,
           3000 + Math.random() * 2500, 0.06, 0.25);
    }
  }

  /** Zeigt die Kaufbestätigung aus <template data-purchase> an. */
  function showPurchase() {
    var tpl = document.querySelector("template[data-purchase]");
    if (!tpl) return;
    var pop = tpl.content.firstElementChild.cloneNode(true);
    tpl.remove();
    var old = document.querySelector("body > .purchase-pop");
    if (old) old.remove();
    document.body.appendChild(pop);
    katsching();
    if (navigator.vibrate) navigator.vibrate([30, 40, 60]);

    var closed = false;
    function close() {
      if (closed) return;
      closed = true;
      pop.classList.add("closing");
      setTimeout(function () { pop.remove(); }, 260);
    }
    pop.addEventListener("click", close);
    setTimeout(close, 2200);
  }
  document.addEventListener("htmx:afterSwap", showPurchase);

  // Overlays (z. B. „?“ neben dem Titel): eigenes Fenster statt <dialog>/popover,
  // damit es auch auf älteren Tablet-Browsern auf- und zugeht.
  var overlayOpener = null;
  function closeOverlay(ov) {
    if (!ov || ov.hidden) return;
    ov.hidden = true;
    if (overlayOpener) { overlayOpener.focus(); overlayOpener = null; }
  }
  document.addEventListener("click", function (e) {
    var opener = e.target.closest("[data-overlay-open]");
    if (opener) {
      var ov = document.getElementById(opener.dataset.overlayOpen);
      if (!ov) return;
      e.preventDefault();
      overlayOpener = opener;
      ov.hidden = false;
      var btn = ov.querySelector("[data-overlay-close]");
      if (btn) btn.focus();
      return;
    }
    var open = e.target.closest("[data-overlay]");
    if (!open) return;
    // Schließen per Knopf oder Tippen auf den abgedunkelten Hintergrund
    if (e.target === open || e.target.closest("[data-overlay-close]")) closeOverlay(open);
  });
  document.addEventListener("keydown", function (e) {
    if (e.key === "Escape") closeOverlay(document.querySelector("[data-overlay]:not([hidden])"));
  });

  // Netzwerkfehler bei htmx-Anfragen sichtbar machen
  document.addEventListener("htmx:sendError", function () {
    toast(body.dataset.networkError);
  });
})();
