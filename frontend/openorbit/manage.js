/* OpenOrbit panel — Manage (fork, user request 2026-12-20; panel.py api_manage, /api/manage...): which Discord account each save belongs to,
   for the OpenOrbit client (Remote access with the Discord sign-in: remote_gateway.py, remote_accounts.py). A player signed in with Discord
   sees, plays, renames and deletes only their own saves. Players who signed in recently (the gateway keeps them in memory only) can be
   picked; any Discord user ID can be typed. This page is the panel's only: the client has no admin side. */
'use strict';

async function renderManage() {
  let d;
  try { d = await api('/api/manage'); } catch (e) { return $('#content').replaceChildren(h('div', { class: 'card' }, h('div', { class: 'empty' }, h('p', null, e.message)))); }
  if (S.page !== 'manage') return;
  const link = (save, discord, name) => act(async () => { await api('/api/manage/link', { id: save.id, discord, name }); renderManage(); },
    discord ? T('{0} is linked to {1}.', save.name, name || discord) : T('{0} is no longer linked.', save.name));
  const chooser = save => {
    const idIn = h('input', { class: 'input mono', placeholder: T('Discord user ID'), style: { width: '220px' } });
    const nameIn = h('input', { class: 'input', placeholder: T('Name (to recognise it)'), style: { width: '200px' } });
    const recent = d.recent.length ? h('div', { class: 'stack', style: { gap: '6px' } },
      h('div', { class: 'muted small' }, T('Signed in recently with Discord:')),
      h('div', { class: 'row wrap', style: { gap: '6px' } }, d.recent.map(u => btn(u.name || u.id, () => { m.close(); link(save, u.id, u.name); }, 'sm ghost', 'user', { title: u.id }))))
      : h('div', { class: 'muted small' }, T('No player signed in with Discord since the server started: ask the player to sign in from the OpenOrbit client, or type their Discord user ID.'));
    const m = modal({ title: T('Link {0} to a Discord account', save.name), body: [recent, h('div', { class: 'row wrap', style: { gap: '8px', marginTop: '12px' } }, idIn, nameIn),
      h('div', { class: 'muted small', style: { marginTop: '6px' } }, T('Discord: Settings > Advanced > Developer mode, then right-click the user > Copy User ID.'))],
      foot: [btn(T('Cancel'), () => m.close(), 'ghost'), btn(T('Link'), () => { m.close(); link(save, idIn.value.trim(), nameIn.value.trim()); }, 'primary', 'link')] });
  };
  const state = !d.remote ? T('Remote access is off (Client page): the OpenOrbit client cannot reach this server.')
    : !d.discord ? T('The Discord sign-in is off: fill in the address and the Discord application on the Client page (Remote access). Until then every save is offered to every player.')
      : T('Discord sign-in is on: a player only sees the saves linked to their account.');
  const rows = d.saves.map(s => h('div', { class: 'set-row' },
    h('div', null, h('div', { class: 'name' }, s.name), h('div', { class: 'help' }, [s.pilot, s.level ? T('Level {0}', s.level) : null, s.company].filter(Boolean).join(' · '))),
    h('div', { class: 'ctl row', style: { gap: '8px' } },
      // fork (user request 2026-12-20): the player may use Auto Mode from the OpenOrbit client (its menus: remote_gateway.pilot)
      h('label', { class: 'row small', title: T('This save’s player may turn on and set Auto Mode from the OpenOrbit client.') },
        h('span', { class: 'switch' }, h('input', { type: 'checkbox', checked: s.auto, onchange: e => act(async () => { await api('/api/manage/auto', { id: s.id, on: e.target.checked }); renderManage(); },
          e.target.checked ? T('Auto Mode allowed for {0}.', s.name) : T('Auto Mode no longer allowed for {0}.', s.name)) }), h('span')), T('Auto Mode')),
      s.discord ? h('span', { class: 'pill', title: s.discord.id }, icon('user'), s.discord.name || s.discord.id) : h('span', { class: 'muted small' }, T('Not linked')),
      btn(s.discord ? T('Change') : T('Link'), () => chooser(s), 'sm', 'link'),
      s.discord ? btn(null, async () => { if (await confirmBox(T('Unlink'), T('{0} will no longer be offered to {1} in the OpenOrbit client.', s.name, s.discord.name || s.discord.id))) link(s, '', ''); }, 'sm ghost icon', 'x', { title: T('Unlink') }) : null)));
  $('#content').replaceChildren(h('div', { class: 'stack' },
    h('div', { class: 'card compact' }, h('div', { class: 'row', style: { gap: '10px' } }, dot(d.discord ? 'ok' : 'warn'), h('div', null, state))),
    h('div', { class: 'card compact' }, h('h2', null, icon('users'), T('Saves and their players')),
      rows.length ? rows : h('div', { class: 'empty' }, T('No save yet.')))));
}
