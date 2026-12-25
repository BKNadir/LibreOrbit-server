"""Compares the groups (group.py) on both servers with the three pilots of clan_diff: invitations, the group's window, leader, pings,
following, the members' state, who sees whom, a member who leaves the server and comes back.

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('clans', os.path.join(HERE, '..', 'clan_diff', 'compare.py'))
C = importlib.util.module_from_spec(spec)
spec.loader.exec_module(C)

C.FILE = os.path.abspath(__file__)
C.SHOWN = re.compile(r'Group|^Invitation|^Ping|^LeaderCh|^MemberLeave|^HeroMove')
C.TEXT = re.compile(r'^0\|A\|STM\|msg_grp')
C.LOGGED = r'panic|Traceback|error'
C.WHERE = [(12000, 6000), (12200, 6000), (5000, 9000)]        # the guest is out of sight
C.RANDOM += ('inviterId', 'candidateId', 'leaderId', 'playerId')
FLAGS = {'active': 'ActivityModule', 'cloaked': 'CloakDeviceActivityModule', 'inFight': 'FightActivityModule',
         'blockingInvitations': 'InvitationBlockModule'}


def keep(self, name, f):
    """The members' state comes once a second: the merged values are compared instead."""
    st = self.__dict__.setdefault('members', {})
    new = f.get('members', []) if name == 'GroupInitializationCommand' else [f] if name == 'GroupMemberInitializationCommand' else []
    for m in new:
        s = st[m['id']] = {v['_']: v for v in m.values() if isinstance(v, dict)}
        s.update({mod: {'_': mod, 'active': m[k]} for k, mod in FLAGS.items()})
        s['MemberLoggedOutModule'] = {'_': 'MemberLoggedOutModule', 'loggedOut': m['loggedOut']}
        s['LevelModule'] = {'_': 'LevelModule', 'level': m['level']}
    if name == 'GroupMemberUpdateCommand':
        st.setdefault(f['playerId'], {}).update({v['_']: v for v in f['updates']})
        return True
    return False


C.Client.keep = keep


def state(p, note):
    p.look('ships: ' + note)
    p.steps.append(('state: ' + note, p.mask({w: {str(u): s for u, s in getattr(c, 'members', {}).items()} for w, c in p.clients.items()})))


def script(p, uids):
    do, main, guest, extra = p.do, uids['main'], uids['guest'], uids['extra']
    for name in ('LeaveGroupRequest', 'PingPositionRequest', 'PingMemberRequest', 'FollowRequest', 'KickMemberRequest', 'ChangeLeaderRequest',
                 'InvitationModeRequest', 'InvitationAcceptRequest', 'InvitationRejectRequest', 'InvitationCancelRequest'):
        do('main', name, 'without a group')
    for name in ('Nobody', 'tester', '', 'guest', ' Guest '):
        do('main', 'InvitationCreationRequest', repr(name), name=name)
    do('guest', 'InvitationRejectRequest', inviterId=main)
    do('guest', 'InvitationRejectRequest', 'again', inviterId=main)
    do('main', 'GroupInvitationRequest', candidateId=guest)
    do('main', 'InvitationCancelRequest', candidateId=guest)
    do('guest', 'InvitationAcceptRequest', 'taken back', inviterId=main)
    do('guest', 'GroupInvitationBlockToggleRequest')
    do('main', 'GroupInvitationRequest', 'blocked', candidateId=guest)
    do('guest', 'GroupInvitationBlockToggleRequest')
    do('extra', 'GroupInvitationRequest', 'crossed', candidateId=guest)
    do('main', 'GroupInvitationRequest', 'crossed', candidateId=guest)
    p.look('ships: before')
    do('guest', 'InvitationAcceptRequest', 'the group begins', inviterId=main)
    state(p, 'two members')
    do('main', 'AttackLaserRequest', 'a member', targetId=guest)
    do('guest', 'InvitationCreationRequest', 'only the leader invites', name='extra')
    do('extra', 'GroupInvitationRequest', 'already in a group', candidateId=guest)
    mode = lambda who, n: do(who, 'InvitationModeRequest', str(n), mode={'_': 'InvitationModeModule', 'mode': n})
    mode('guest', 1)
    mode('main', 7)
    mode('main', 1)
    do('guest', 'InvitationCreationRequest', 'everyone invites', name='Extra')
    do('extra', 'InvitationAcceptRequest', inviterId=guest)
    state(p, 'three members')
    do('main', 'PingPositionRequest', x=100, y=200)
    do('main', 'PingPositionRequest', 'too soon', x=100, y=200)
    time.sleep(1.1)
    do('main', 'PingMemberRequest', memberId=guest)
    do('main', 'FollowRequest', memberId=guest)
    do('main', 'FollowRequest', 'unknown', memberId=5)
    do('guest', 'ChangeLeaderRequest', 'not the leader', memberId=guest)
    do('main', 'ChangeLeaderRequest', memberId=guest)
    do('main', 'KickMemberRequest', 'not the leader', memberId=extra)
    do('guest', 'KickMemberRequest', 'oneself', memberId=guest)
    # the guest leaves the server and comes back
    p.clients.pop('guest').s.close()
    p.steps.append(('the guest is away', None))
    for c in p.clients.values():
        c.got.clear()
    p.settle(2.5)
    p.steps[-1] = (p.steps[-1][0], p.mask({w: list(c.got) for w, c in p.clients.items()}))
    do('main', 'FollowRequest', 'away', memberId=guest)
    state(p, 'the guest is away')
    c = p.clients['guest'] = C.Client(p.sessions['guest'])
    end = time.time() + 20
    while time.time() < end and not c.ready:
        p.settle()
    p.settle(3)
    p.steps.append(('the guest is back', p.mask({'guest': list(c.got)})))
    state(p, 'the guest is back')
    do('guest', 'KickMemberRequest', memberId=extra)
    state(p, 'the extra save was removed')
    do('main', 'GroupInvitationRequest', 'a member invites', candidateId=extra)
    do('main', 'LeaveGroupRequest', 'the group ends')
    p.look('ships: no group')


C.SCRIPT = script

if __name__ == '__main__':
    sys.exit(C.main())
