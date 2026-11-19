// Gizli Battlelog oturum penceresine her sayfa yüklemesinde enjekte edilir.
//  - Oturum kapalıysa EA'nın tek oturum açma adresine gider; EA çerezi geçerliyse
//    şifre sorulmadan Battlelog'a geri dönülür (otomatik giriş).
//  - Launcher'ın katılma isteğini Battlelog'un kendi akışıyla (gamemanager.joinServerByGuid)
//    çalıştırır.
//  - Giriş ve katılma durumunu `session_report` komutuyla launcher'a bildirir.
(function () {
  if (location.hostname !== 'battlelog.battlefield.com') return;
  if (window.top !== window || window.__blLauncher) return;
  window.__blLauncher = true;

  var PENDING_KEY = 'bl_pending_join';
  var AUTOLOGIN_KEY = 'bl_autologin_t';
  var PENDING_MAX_AGE = 15 * 60 * 1000;
  var AUTOLOGIN_RETRY = 2 * 60 * 1000;
  var JOIN_WATCH = 5 * 60 * 1000;
  var LOGIN_URL = 'https://accounts.ea.com/connect/auth?locale=en_US&state=bf3' +
    '&redirect_uri=https%3A%2F%2Fbattlelog.battlefield.com%2Fsso%2F%3Ftokentype%3Dcode' +
    '&response_type=code&client_id=battlelog&display=web%2Flogin';
  var PLATFORM_PC = 1;
  var GAME_BF3 = 2;
  // Battlelog'un gameServerRoleTypes.SOLDIER değeri. Rol verilmezse slot ayırma
  // adresine "undefined" yazılır ve Battlelog "Something went wrong" hatası verir.
  var ROLE_SOLDIER = 1;

  var joinTimer = null;
  var joinWatchUntil = 0;

  function report(kind, state, text) {
    try {
      window.__TAURI_INTERNALS__.invoke('session_report', {
        kind: kind, state: state || null, text: text || null,
      }).catch(function () {});
    } catch (e) {}
  }

  function session() {
    var S = window.S;
    return (S && S.globalContext && S.globalContext.session) || null;
  }

  function pending() {
    try {
      var p = JSON.parse(sessionStorage.getItem(PENDING_KEY) || 'null');
      if (p && Date.now() - p.t < PENDING_MAX_AGE) return p;
      sessionStorage.removeItem(PENDING_KEY);
    } catch (e) {}
    return null;
  }

  function setPending(guid) {
    try { sessionStorage.setItem(PENDING_KEY, JSON.stringify({ guid: guid, t: Date.now() })); } catch (e) {}
  }

  /* ---------- oturumlu istek köprüsü (bkz. bridge.rs) ---------- */

  window.__blFetch = function (id, method, path, form) {
    function reply(ok, status, body) {
      try {
        window.__TAURI_INTERNALS__.invoke('session_reply', {
          id: id, ok: ok, status: status, body: body,
        }).catch(function () {});
      } catch (e) {}
    }
    var s = session();
    if (!s || !s.isLoggedIn) { reply(false, 0, 'not_logged_in'); return; }
    if (!/^\/bf3\/[A-Za-z0-9\/_-]*$/.test(String(path))) { reply(false, 0, 'bad_path'); return; }

    var post = method === 'POST';
    var headers = { 'X-Requested-With': 'XMLHttpRequest' };
    if (!post) headers['X-AjaxNavigation'] = '1';   // sayfa yerine JSON veri döndürür
    var opts = { method: post ? 'POST' : 'GET', credentials: 'same-origin', headers: headers };
    if (post) {
      var params = new URLSearchParams(form || {});
      params.set('post-check-sum', s.postChecksum);
      opts.body = params;
    }
    fetch(path, opts)
      .then(function (r) { return r.text().then(function (t) { reply(r.ok, r.status, t); }); })
      .catch(function (e) { reply(false, 0, String(e)); });
  };

  /* ---------- otomatik giriş ---------- */

  function autoLogin() {
    var last = 0;
    try { last = +sessionStorage.getItem(AUTOLOGIN_KEY) || 0; } catch (e) {}
    if (Date.now() - last < AUTOLOGIN_RETRY) {
      // Az önce denendi ve olmadı; döngüye girmemek için bekle.
      report('logged_out');
      return;
    }
    try { sessionStorage.setItem(AUTOLOGIN_KEY, String(Date.now())); } catch (e) {}
    report('logging_in');
    var link = document.querySelector('a[href*="accounts.ea.com/connect/auth"]');
    location.href = link ? link.href : LOGIN_URL;
  }

  /* ---------- katılma ---------- */

  function runJoin() {
    if (joinTimer) clearInterval(joinTimer);
    var tries = 0;
    joinTimer = setInterval(function () {
      var p = pending();
      if (!p || ++tries > 200) { clearInterval(joinTimer); return; }

      var s = session(), gm = window.gamemanager;
      if (!s || !gm || typeof gm.joinServerByGuid !== 'function') return;

      clearInterval(joinTimer);
      if (!s.isLoggedIn) return;   // istek bekler; boot() girişi başlatır, girişten sonra çalışır

      sessionStorage.removeItem(PENDING_KEY);
      var password = pendingPassword;
      var friend = pendingFriend;
      pendingPassword = null;
      pendingFriend = null;
      joinWatchUntil = Date.now() + JOIN_WATCH;
      var go = function () {
        report('join', 'REQUESTED');
        // Battlelog'un kendi "Join server" düğmesiyle aynı argümanlar; arkadaş verilirse onun yanına.
        gm.joinServerByGuid(p.guid, PLATFORM_PC, GAME_BF3, friend, ROLE_SOLDIER);
      };
      if (password == null) { go(); return; }

      // Şifreli sunucu: Battlelog'un kendi şifre penceresi yerine şifreyi launcher'dan alırız.
      // Battlelog, doğrulanmış şifreyi session.serverPassword'da bulunca sormadan katılır.
      report('join', 'CHECKING_PASSWORD');
      // Battlelog bu geri çağrıyı bazen iki kez çalıştırıyor; yalnızca ilkini dikkate al.
      var answered = false;
      window.launcher.verifyPassword(GAME_BF3, p.guid, password, function (ok) {
        if (answered) return;
        answered = true;
        if (!ok) { joinWatchUntil = 0; report('join', 'WRONG_PASSWORD'); return; }
        s.serverPassword = password;
        go();
      });
    }, 300);
  }

  // Şifre yalnızca bellekte tutulur; giriş yönlendirmesi olursa kaybolur ve Battlelog sorar.
  var pendingPassword = null;
  var pendingFriend = null;     // arkadaşın yanına katılırken onun persona kimliği

  window.__blJoin = function (guid, password, friendPersonaId) {
    if (!/^[0-9a-fA-F-]{36}$/.test(String(guid))) return;
    pendingPassword = typeof password === 'string' && password.length ? password : null;
    pendingFriend = /^[0-9]{1,20}$/.test(String(friendPersonaId)) ? String(friendPersonaId) : null;
    setPending(guid);
    var s = session();
    if (s && !s.isLoggedIn) { autoLogin(); return; }
    runJoin();
  };

  /** Kampanyayı başlat (sitedeki "Play campaign" düğmesiyle aynı çağrı). */
  window.__blCampaign = function () {
    var gm = window.gamemanager;
    if (!gm || typeof gm.launchCampaign !== 'function') return;
    report('join', 'CAMPAIGN');
    gm.launchCampaign(GAME_BF3);
  };

  /** Herkese açık co-op eşleşmesi: Battlelog'un coop.startCoopQuickMatch akışı. */
  window.__blCoop = function (level, difficulty) {
    if (!/^(any|COOP_\d{3})$/.test(level) || !/^(EASY|NORMAL|HARD)$/.test(difficulty)) return;
    var gm = window.gamemanager, b = window.base;
    if (!gm || !b || typeof b.ajaxPostJson !== 'function') return;
    var go = function () {
      report('join', 'COOP_REQUESTED');
      b.ajaxPostJson('/bf3/coop/startPublic/' + level + '/' + difficulty + '/', function (ok, r) {
        if (r && r.message === 'OK' && r.data) {
          report('join', 'COOP_STARTED');
          gm.coopPublicStart(r.data);
        } else {
          report('join', 'COOP_FAILED', (r && r.message) || 'Could not start CO-OP Public.');
        }
      });
    };
    if (typeof gm.checkJoinCoopRequirements === 'function') {
      gm.checkJoinCoopRequirements(GAME_BF3, function () { window.__blCoop(level, difficulty); }, go);
    } else go();
  };

  window.__blLeaveQueue = function () {
    var gm = window.gamemanager;
    if (!gm || typeof gm.leaveQueue !== 'function') return;
    gm.leaveQueue();
    joinWatchUntil = 0;
    report('join', 'QUEUE_LEFT');
  };

  function captureHash() {
    var m = location.hash.match(/bljoin=([0-9a-fA-F-]{36})/);
    if (!m) return;
    setPending(m[1]);
    try { history.replaceState(null, '', location.pathname + location.search); } catch (e) {}
  }

  /* ---------- durum izleme ---------- */

  function visibleText(selector) {
    var el = document.querySelector(selector);
    if (!el || !el.getClientRects().length) return '';
    return (el.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 280);
  }

  /** Battlelog'un alt katılma çubuğunun (unified game manager) launcher'a gönderilen özeti. */
  function ugmSnapshot() {
    var u = window.unifiedgamemanager;
    var m = u && u.getUgmModel && u.getUgmModel();
    var a = m && (m.toJSON ? m.toJSON() : m.attributes);
    if (!a) return null;
    var pm = a.playingMp && typeof a.playingMp === 'object' ? a.playingMp : null;
    var sv = a.server && typeof a.server === 'object' ? a.server : null;
    return {
      hidden: !!(a.isHidden && a.hidden !== false),
      error: !!a.error, warning: !!a.warning,
      state: a.state || '', message: a.message || '',
      queue: a.queue || false,
      online: !!a.onlineGame, coop: !!a.coop, campaign: !!a.campaign,
      gotoGame: !!a.gotoGame, focusGame: !!a.focusGame,
      playing: pm ? {
        serverName: pm.serverName || '', serverGuid: pm.serverGuid || '', levelName: pm.levelName || '',
        gameMode: pm.gameMode || '', game: pm.game, platform: pm.platform, role: pm.role,
      } : null,
      server: sv ? {
        name: sv.name || '', guid: sv.guid || '', map: sv.map || '', mapMode: sv.mapMode || '',
        punkbuster: !!sv.punkbuster, fairfight: !!sv.fairfight, hasPassword: !!sv.hasPassword,
      } : null,
      buttons: ['ugm-close', 'ugm-reset', 'ugm-reconnect', 'ugm-launch-game', 'ugm-leave-queue']
        .filter(function (id) { return !!document.getElementById(id); }),
    };
  }

  /** "You are already running another Battlelog game" hatasını launcher'a bildirir;
   *  launcher bunu otomatik düzeltip yeniden katılır. */
  function hookErrors() {
    if (window.__blErrorsHooked || !window.launcher || typeof launcher.registerForEvent !== 'function') return;
    window.__blErrorsHooked = true;
    launcher.registerForEvent('error.anotherGameRunning', function () {
      report('join', 'ANOTHER_GAME', 'You are already running another Battlelog game');
    });
  }

  function watch() {
    hookErrors();
    var lastJoin = '', lastDialog = '', lastReceipt = '', lastUgm = '';
    setInterval(function () {
      var ugm = '';
      try { ugm = JSON.stringify(ugmSnapshot()); } catch (e) { ugm = ''; }
      if (ugm && ugm !== lastUgm) { lastUgm = ugm; report('ugm', null, ugm); }

      var gm = window.gamemanager;
      var ls = (gm && gm.launcherState) || {};
      // Sunucu doluysa Battlelog sıraya alır; sıradaki yerimiz launcherState.queue'da.
      var inQueue = ls.name === 'launch_queue';
      var state = inQueue ? 'QUEUE' : (ls.gameState || ls.name || '');
      var text = inQueue
        ? String(((ls.queue && ls.queue.beforeYou) || 0) + 1)
        : (ls.errorMessage || ls.gameStatePretty || '');
      var key = state + '|' + text;
      if (key !== lastJoin) {
        lastJoin = key;
        if (state) report('join', String(state), String(text));
        if (state === 'State_Game') joinWatchUntil = 0;
      }

      var receipt = visibleText('#receipt-container .receipt');
      if (receipt !== lastReceipt) {
        lastReceipt = receipt;
        if (receipt) report('notice', null, receipt);
      }

      // Katılma sırasında açılan diyalog (şifre, PunkBuster, EA App kapalı...) kullanıcıdan
      // bir şey ister; launcher pencereyi gösterir. Diğer zamanlardaki diyaloglar yok sayılır.
      var dialog = Date.now() < joinWatchUntil ? visibleText('#dialog-container > *') : '';
      if (dialog !== lastDialog) {
        lastDialog = dialog;
        report(dialog ? 'attention' : 'attention_clear', null, dialog);
      }
    }, 500);
  }

  /* ---------- başlangıç ---------- */

  function boot() {
    captureHash();
    var tries = 0;
    var timer = setInterval(function () {
      var s = session();
      if (!s) { if (++tries > 100) clearInterval(timer); return; }
      clearInterval(timer);
      if (!s.isLoggedIn) { autoLogin(); return; }
      // state: aktif askerin kimliği ve adı ("<personaId>:<ad>"), Asker sayfası için.
      var ap = S.globalContext.staticContext && S.globalContext.staticContext.activePersona;
      var persona = ap && ap.personaId ? ap.personaId + ':' + (ap.personaName || '') : null;
      report('logged_in', persona, (s.user && s.user.username) || '');
      // Sahip olunan paketler (Premium = 1024, Back to Karkand = 512…): kilitli/açık hesabı için
      report('avatar', null, (s.user && s.user.gravatarMd5) || '');
      report('expansions', null, Object.keys(s.userGameExpansions || {}).filter(function (k) { return /^\d+$/.test(k) && +k <= 16384; }).join(','));
      watch();
      runJoin();
    }, 300);
  }

  window.addEventListener('hashchange', function () { captureHash(); runJoin(); });
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot);
  else boot();
})();
