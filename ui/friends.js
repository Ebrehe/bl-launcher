'use strict';

// Arkadaşlar sayfası: liste ve varlık durumu, arkadaşın sunucusuna katılma, arkadaşlık
// istekleri, arkadaşlıktan çıkarma. Sohbet bilerek yok.
const Friends = (() => {
  // Battlelog'un userPresenceStates bitleri. Değer 32 bitten büyük olabildiği için BigInt.
  const P = {
    ONLINE_WEB: 1n, ONLINE_TABLET: 2n, ONLINE_MOBILE: 4n, ONLINE_GAME: 8n, ONLINE_ORIGIN: 16n,
    PLAYING_MP: 256n, PLAYING_COOP: 512n, PLAYING_ORIGIN: 1024n, AWAY_WEB: 65536n, AWAY_ORIGIN: 131072n,
  };
  const GAME_NAMES = { 1: 'Bad Company 2', 2: 'Battlefield 3', 2048: 'Battlefield 4', 4096: 'Medal of Honor Warfighter', 8192: 'Battlefield Hardline' };
  const GROUPS = [['playing', 'In game'], ['online', 'Online'], ['away', 'Away'], ['offline', 'Offline']];

  const st = { friends: [], requests: [], loaded: false, loading: false, error: '', busy: new Set() };
  let onCount = () => {};

  const has = (presence, bit) => {
    try { return (BigInt((presence && presence.presenceStates) || 0) & bit) !== 0n; } catch (e) { return false; }
  };

  /** Bir arkadaşın durumu: grup, açıklama ve varsa katılınabilecek sunucu. */
  function describe(f) {
    const p = f.presence || {};
    if (has(p, P.PLAYING_MP)) {
      const pm = p.playingMp || {};
      const bf3 = +pm.game === 2 && +pm.platform === 1;
      if (!bf3) return { group: 'playing', text: 'Playing ' + (GAME_NAMES[pm.game] || 'another game') };
      const where = [pm.serverName, pm.levelName && mapName(pm.levelName), MODES[pm.gameMode]].filter(Boolean).join(' · ');
      return {
        group: 'playing',
        text: where || 'Playing multiplayer',
        join: pm.serverGuid ? { guid: String(pm.serverGuid), name: pm.serverName || '', friend: pm.personaId ? String(pm.personaId) : null } : null,
      };
    }
    if (has(p, P.PLAYING_COOP)) return { group: 'playing', text: 'Playing co-op' };
    if (has(p, P.ONLINE_GAME)) return { group: 'playing', text: 'In game (menu)' };
    if (has(p, P.PLAYING_ORIGIN)) {
      const title = p.playingOrigin && p.playingOrigin.gameTitle;
      return { group: 'playing', text: title ? 'Playing ' + title : 'Playing another game' };
    }
    if (has(p, P.ONLINE_WEB) || has(p, P.ONLINE_ORIGIN) || has(p, P.ONLINE_MOBILE) || has(p, P.ONLINE_TABLET)) {
      return { group: 'online', text: 'Online' };
    }
    if (has(p, P.AWAY_WEB) || has(p, P.AWAY_ORIGIN)) return { group: 'away', text: 'Away' };
    return { group: 'offline', text: 'Offline' };
  }

  function avatar(user) {
    const name = String(user.username || '?');
    const box = el('span', { class: 'avatar', 'aria-hidden': 'true' }, name.slice(0, 1).toUpperCase());
    if (user.gravatarMd5 && /^[0-9a-f]{32}$/.test(user.gravatarMd5)) {
      const img = icon(`https://secure.gravatar.com/avatar/${user.gravatarMd5}?s=80&d=404`, 'avatar-img');
      if (img) box.append(img);
    }
    return box;
  }

  /** Opens a friend's Battlefield 3 soldier on the Soldier page. */
  async function openProfile(user) {
    setStatus(`Opening ${user.username}…`);
    try {
      const list = await invoke('user_personas', { username: user.username });
      if (!list.length) { setStatus(`${user.username} has no Battlefield 3 PC soldier.`, 'error'); return; }
      setStatus('');
      Soldier.open({ id: list[0].personaId, name: list[0].personaName });
      setView('soldier');
    } catch (err) {
      setStatus(String(err), 'error');
    }
  }

  /* ---------- işlemler ---------- */

  async function load(manual) {
    if (st.loading) return;
    st.loading = true;
    if (manual) render();
    try {
      const data = await invoke('friends');
      st.friends = Array.isArray(data.friends) ? data.friends : [];
      st.requests = Array.isArray(data.requests) ? data.requests : [];
      st.error = '';
      st.loaded = true;
    } catch (err) {
      st.error = String(err);
    } finally {
      st.loading = false;
    }
    onCount(st.friends.filter((f) => describe(f).group !== 'offline').length, st.requests.length);
    render();
  }

  async function act(action, user) {
    const id = String(user.userId);
    if (st.busy.has(id)) return;
    if (action === 'remove') {
      const ok = await confirmBox(`Remove ${user.username} from your friends?`, 'Remove');
      if (!ok) return;
    }
    st.busy.add(id);
    render();
    try {
      await invoke('friend_action', { action, userId: id });
      const done = { accept: 'Friend request accepted', decline: 'Friend request declined', remove: 'Removed from friends' }[action];
      setStatus(`${done}: ${user.username}`, 'ok');
    } catch (err) {
      setStatus(String(err), 'error');
    } finally {
      st.busy.delete(id);
    }
    await load(false);
  }

  function confirmBox(text, okLabel) {
    const dlg = $('confirm-dialog');
    $('confirm-text').textContent = text;
    $('confirm-ok').textContent = okLabel;
    return new Promise((resolve) => {
      const done = (v) => {
        $('confirm-ok').removeEventListener('click', onOk);
        $('confirm-cancel').removeEventListener('click', onNo);
        dlg.removeEventListener('cancel', onNo);
        if (dlg.open) dlg.close();
        resolve(v);
      };
      const onOk = () => done(true);
      const onNo = (e) => { if (e) e.preventDefault(); done(false); };
      $('confirm-ok').addEventListener('click', onOk);
      $('confirm-cancel').addEventListener('click', onNo);
      dlg.addEventListener('cancel', onNo);
      dlg.showModal();
      $('confirm-cancel').focus();
    });
  }

  /* ---------- çizim ---------- */

  function requestRow(r) {
    const user = r.user || r.fromUser || r;
    const busy = st.busy.has(String(user.userId));
    return el('li', { class: 'friend' },
      avatar(user),
      el('div', { class: 'friend-main' },
        el('span', { class: 'friend-name' }, user.username || '—'),
        el('span', { class: 'friend-status' }, 'Wants to be your friend')),
      el('div', { class: 'friend-actions' },
        el('button', { class: 'btn btn-primary btn-small', disabled: busy, onclick: () => act('accept', user) }, 'Accept'),
        el('button', { class: 'btn btn-small', disabled: busy, onclick: () => act('decline', user) }, 'Decline')));
  }

  function friendRow(f) {
    const d = describe(f);
    const busy = st.busy.has(String(f.userId));
    return el('li', { class: 'friend' },
      avatar(f),
      el('div', { class: 'friend-main' },
        el('span', { class: 'friend-name' }, f.username),
        el('span', { class: 'friend-status st-' + d.group, title: d.text }, d.text)),
      el('div', { class: 'friend-actions' },
        el('button', { class: 'btn btn-small', 'data-tip': 'Open this player’s soldier', onclick: () => openProfile(f) }, 'Profile'),
        d.join ? el('button', {
          class: 'btn btn-primary btn-small',
          title: 'Join your friend’s server',
          onclick: () => join(d.join.guid, null, { name: d.join.name, friend: d.join.friend }),
        }, 'Join') : null,
        el('button', {
          class: 'btn btn-ghost btn-small btn-icon', disabled: busy,
          title: 'Remove friend', 'aria-label': `Remove ${f.username} from friends`,
          onclick: () => act('remove', f),
        }, '✕')));
  }

  function render() {
    const body = $('friends-body');
    if (!body) return;
    const q = state.query.trim().toLowerCase();
    const match = (u) => !q || String(u.username || '').toLowerCase().includes(q);

    const parts = [];
    if (!st.loaded) {
      parts.push(el('p', { class: 'friends-empty' },
        st.error || (state.loggedIn ? 'Loading friends…' : 'Waiting for the Battlelog session…')));
    } else {
      if (st.error) parts.push(el('p', { class: 'detail-error' }, st.error));
      const reqs = st.requests.filter((r) => match(r.user || r.fromUser || r));
      if (reqs.length) {
        parts.push(el('section', { class: 'friend-group' },
          el('h2', {}, `Friend requests (${reqs.length})`), el('ul', {}, reqs.map(requestRow))));
      }
      const byGroup = {};
      for (const f of st.friends.filter(match)) (byGroup[describe(f).group] = byGroup[describe(f).group] || []).push(f);
      for (const [key, title] of GROUPS) {
        const list = (byGroup[key] || []).sort((a, b) => String(a.username).localeCompare(String(b.username), 'en'));
        if (!list.length) continue;
        parts.push(el('section', { class: 'friend-group' },
          el('h2', {}, `${title} (${list.length})`), el('ul', {}, list.map(friendRow))));
      }
      if (!st.friends.length) parts.push(el('p', { class: 'friends-empty' }, 'Your friends list is empty.'));
      else if (q && !parts.some((p) => p.classList && p.classList.contains('friend-group'))) {
        parts.push(el('p', { class: 'friends-empty' }, 'No friend matches this name.'));
      }
    }
    body.replaceChildren(...parts);
  }

  return {
    init(countCallback) { onCount = countCallback; render(); },
    load,
    render,
  };
})();
