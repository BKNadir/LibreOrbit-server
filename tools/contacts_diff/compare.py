"""Compares the contacts (contacts.py) on both servers with the three pilots of clan_diff: requests, answers, withdrawals, blocking, refused invitations,
a clan's members, the list's rows, a contact who leaves the server and comes back, then the lists in the saves.

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('clans', os.path.join(HERE, '..', 'clan_diff', 'compare.py'))
C = importlib.util.module_from_spec(spec)
spec.loader.exec_module(C)

C.FILE = os.path.abspath(__file__)
C.SHOWN = re.compile(r'Contact|^FoundClan|^ApplyClan')
C.TEXT = re.compile(r'^0\|A\|STM\|(log_msg_|msg_grp)')
C.LOGGED = r'panic|Traceback|error'
C.RANDOM += ('contactUserIds',)
C.KEPT = ('contacts',)
CREATE, ACCEPT, REJECT, WITHDRAW, REMOVE, BLOCK, UNBLOCK = range(7)
NOTES = ('ask', 'accept', 'refuse', 'withdraw', 'remove', 'block', 'unblock')


def keep(self, name, f):
    """The rows also change with the level and the map of others, when the server looks: the whole list is compared at each step."""
    rows = self.__dict__.setdefault('rows', {})
    if name == 'ContactListRemoveContactsCommand':
        for uid in f['contactUserIds']:
            rows.pop(uid, None)
        return True
    if name == 'ContactListInitializationCommand':
        rows.clear()
        self.first = f
        f = f['contactsCommand']
    elif name != 'ContactListUpdateContactsCommand':
        return False
    for e in f['contacts']:
        rows[e['typeCommand']['userId']] = e
    return True


C.Client.keep = keep


def script(p, uids):
    names = {'main': 'tester', 'guest': 'guest', 'extra': None}

    def look(note):
        time.sleep(2.4)
        p.settle()
        rows = {w: sorted((json.dumps(p.mask(e), sort_keys=True) for e in getattr(c, 'rows', {}).values())) for w, c in p.clients.items()}
        p.steps.append(('rows: ' + note, rows))

    def ask(who, kind, name, note='', uid=0):
        p.do(who, 'ContactRequest', '%s %s %s' % (NOTES[kind], name, note), contactRequestType=kind, userName=name, userId=uid)

    def page(who, start=0):
        p.do(who, 'ContactListRequest', 'from %d' % start, startIndex=start)

    p.settle(1)
    p.steps.append(('first lists', p.mask({w: getattr(c, 'first', None) for w, c in p.clients.items()})))
    main, guest, extra = (next(f['userName'] for f in [json.load(open(p.r.slot(n), encoding='utf8'))['pilot']]) if n else 'guest'
                          for n in ('main', None, 'second'))
    look('start')
    ask('main', CREATE, 'Nobody')
    ask('main', CREATE, main, 'oneself')
    ask('main', ACCEPT, guest, 'without a request')
    ask('main', CREATE, guest.upper())
    page('guest')
    look('asked')
    ask('main', CREATE, guest, 'twice')
    ask('main', WITHDRAW, guest)
    look('withdrawn')
    ask('main', CREATE, guest)
    ask('guest', REJECT, main)
    look('refused')
    ask('main', CREATE, guest, 'after a refusal')
    ask('guest', ACCEPT, '', 'by its row', uid=uids['main'])
    look('friends')
    page('main')
    ask('main', CREATE, guest, 'already')
    ask('extra', CREATE, main)
    ask('main', CREATE, extra, 'crossed: accepted')
    look('two friends')
    page('main')
    page('main', 1)
    ask('guest', REMOVE, main)
    look('removed')
    ask('main', BLOCK, extra)
    ask('extra', CREATE, main, 'blocked')
    look('blocked')
    ask('extra', CREATE, guest)
    ask('guest', BLOCK, extra, 'who asked')
    look('blocked after a request')
    ask('main', UNBLOCK, extra)
    ask('main', UNBLOCK, extra, 'twice')
    ask('main', BLOCK, main, 'oneself')
    ask('main', 9, guest, 'unknown kind') if len(NOTES) > 9 else None
    p.do('guest', 'ContactListBlockInvitationsModule', 'on', blockAllInvitations=True)
    ask('main', CREATE, guest, 'invitations off')
    look('invitations off')
    p.do('guest', 'ContactListBlockInvitationsModule', 'off', blockAllInvitations=False)
    ask('extra', WITHDRAW, main)
    ask('main', CREATE, extra)
    ask('extra', ACCEPT, main)
    look('friends again')
    # one clan
    clan = p.do('main', 'FoundClanRequest', clanTag='ALP', clanName='Alpha', clanDescription='x')['FoundClanCommand']['clanId']
    p.do('extra', 'DelClanRequest')
    n = p.do('extra', 'ApplyClanRequest', clanId=clan, message='hi')['ApplyClanCommand']['applyId']
    p.do('main', 'ApplyAcceptRequest', applyId=n)
    look('same clan')
    # a contact who leaves and comes back
    p.clients.pop('extra').s.close()
    time.sleep(1)
    look('one left')
    p.clients['extra'] = C.Client(p.sessions['extra'])
    end = time.time() + 30
    while time.time() < end and not p.clients['extra'].ready:
        p.settle()
    look('back')
    p.steps.append(('list of the one back', p.mask(getattr(p.clients['extra'], 'first', None))))


C.SCRIPT = script

if __name__ == '__main__':
    sys.exit(C.main())
