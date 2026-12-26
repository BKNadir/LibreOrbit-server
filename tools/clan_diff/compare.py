"""Compares the clans (clan.py) on both servers: three pilots (the server's own, a guest, an extra save) found clans, apply, manage members,
ranks, news, mail, treasury and diplomacy, and change company; what each of their clients receives, then the saves and clans.json.

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
Both servers run at once, each in its own network namespace; about a minute. The clients use OpenOrbit's protocol.py.
"""
import copy, difflib, importlib.util, json, os, re, select, socket, subprocess, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('friends', os.path.join(HERE, '..', 'friends_diff', 'compare.py'))
F = importlib.util.module_from_spec(spec)
spec.loader.exec_module(F)
sys.path.insert(0, F.SERVER)
import protocol as P

HASH = re.search(r'CLIENT_HASH: &str = "(\w+)"', open(os.path.join(F.LO_ROOT, 'crates/lo-protocol/src/lib.rs')).read()).group(1)
FILE = os.path.abspath(__file__)      # another comparison (group_diff) replaces this, SCRIPT, FIELDS and SHOWN
SHOWN = re.compile(r'Clan|^Apply|UserMessage|HallOf|CompanyHier|InternalPilotBio')
TEXT = re.compile(r'^0\|(A\|C|A\|STM|LM\|ST\|CRE)\|')
HIDDEN = 'AssetCreate'
LOGGED = r'clan|diplomacy|mail|company changed|panic|Traceback|error'
RANDOM = ('clanId', 'applyId', 'clanApplyId', 'cdrId', 'cdiId', 'diploId', 'toClanId', 'fromClanId', 'id', 'userId', 'who', 'clan',
          'from_clan', 'to', 'uid', 'recipientIds', 'recipient_ids', 'removeUserID', 'newLeaderId', 'clanLeaderId', 'sendUserId', 'balanceUserId', 'senderId')


class Client:
    def __init__(self, session):
        self.s = socket.create_connection(('127.0.0.1', 8081))
        self.framer, self.got, self.ships, self.ready = P.Framer(False), [], {}, False
        payload = P.encode_message('VersionRequest', {'version': HASH})
        self.s.sendall(len(payload).to_bytes(4, 'big') + payload)
        self.send('LoginRequest', userID=1, factionID=1, sessionID=session, version=HASH)
        self.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)

    def send(self, name, /, **f):
        self.s.sendall(P.frame(P.encode_message(name, f)))

    def keep(self, name, f):
        """Whether this is a state to compare at `look` instead of a message."""
        return False

    def read(self):
        """-> whether something about the clans came."""
        new = False
        for payload in self.framer.feed(self.s.recv(1 << 16)):
            for _, name, f, _, _, _, _ in P.messages(payload, True):
                if name == 'ShipCreateCommand' and not f.get('npc'):
                    self.ships[f['userId']] = (f['userName'], f['clanTag'], f['clanDiplomacy']['type'])
                elif name == 'ShipInitializationCommand':
                    self.ready = True
                elif name == 'ShipRemoveCommand':
                    self.ships.pop(f.get('userId'), None)
                if SHOWN.search(name) or (name == 'LegacyModule' and TEXT.search(f.get('message', ''))):
                    if not (HIDDEN and HIDDEN in name) and not self.keep(name, f):
                        self.got.append((name, f))
                        new = True
        return new


class Play:
    def __init__(self, run):
        self.r, self.steps, self.ids, self.clients = run, [], {}, {}

    def settle(self, least=0.3):
        """Reads every client until they have been quiet for a moment."""
        end = time.time() + least
        while time.time() < end:
            ready = select.select([c.s for c in self.clients.values()], [], [], max(0, end - time.time()))[0]
            for c in self.clients.values():
                if c.s in ready and c.read():
                    end = max(end, time.time() + 0.2)

    def do(self, who, name, note='', /, **f):
        for c in self.clients.values():
            c.got.clear()
        self.clients[who].send(name, **f)
        self.settle(1.5 if name in SLOW else 0.3)
        out = {w: copy.deepcopy(c.got) for w, c in self.clients.items()}
        for w, got in out.items():      # Python sends the same window twice when a clan it had a treaty with is deleted
            out[w] = [m for i, m in enumerate(got) if not i or m != got[i - 1]]
        self.steps.append(('%d %s %s %s' % (len(self.steps) + 1, who, name, note), self.mask(out)))
        return {n: x for n, x in out[who]}

    def last_offer(self, who):
        """The id of the newest offer in the window this pilot got."""
        infos = [f['clanAllInfoCommand'] for n, f in self.clients[who].got if n == 'LoginInitClanCommand']
        return infos[-1]['clanDiploReqInfoCommands'][-1]['cdrId']

    def mask(self, x, key=None):
        """Drawn ids are numbered in the order they appear; times are left out."""
        if isinstance(x, dict):
            return {str(self.mask(int(k), 'id')) if str(k).isdigit() and int(k) > 99999 else k: self.mask(v, k) for k, v in x.items()
                    if k not in ('cbs_log', 'cbs_stats', 'deleted', 'key', 'left', 'company_time', 'end_time', 'clan_left_at', 'name_changed_at')}
        if isinstance(x, (list, tuple)):
            return [self.mask(v, key) for v in x]
        if key in RANDOM and isinstance(x, int) and x > 99999:
            return '<%s>' % self.ids.setdefault(x, 'id %d' % (len(self.ids) + 1))
        if key == 'commandText' or not isinstance(x, str):
            return x
        x = re.sub(r'\(\d{6}\)', '(id)', x)
        return re.sub(r'\d{4}-\d\d-\d\d \d\d:\d\d:\d\d', '<time>', x)

    def look(self, note):
        time.sleep(1.6)
        self.settle()
        self.steps.append((note, {w: sorted(c.ships.values()) for w, c in self.clients.items()}))


def script(p, uids):
    do, main, guest, extra = p.do, uids['main'], uids['guest'], uids['extra']
    do('main', 'LoginInitClanRequest', 'without a clan')
    do('main', 'LeaveClanRequest', 'without a clan')
    do('main', 'ApplyAcceptRequest', 'without a clan', applyId=5)
    do('main', 'ClanMemberListRequest', 'without a clan')
    for note, f in (('no tag', {'clanName': 'Alpha'}), ('no name', {'clanTag': 'A'}), ('reserved tag', {'clanTag': 'CM', 'clanName': 'Alpha'}),
                    ('bad tag', {'clanTag': 'a b', 'clanName': 'Alpha'}), ('long name', {'clanTag': 'A', 'clanName': 'x' * 51}),
                    ('long text', {'clanTag': 'A', 'clanName': 'Alpha', 'clanDescription': 'x' * 2001}),
                    ('banned', {'clanTag': 'A', 'clanName': 'Admin'}), ('done', {'clanTag': 'ALP', 'clanName': 'Alpha', 'clanDescription': 'First'}),
                    ('twice', {'clanTag': 'B', 'clanName': 'Beta'})):
        r = do('main', 'FoundClanRequest', note, **f)
        if note == 'done':
            a = r['FoundClanCommand']['clanId']
    offer = lambda who, note, kind, to: do(who, 'ClanNewDiplomacyRequest', note, diploForm=kind, diploClanID=to, desc='please')
    first = lambda r: ((r.get('ClanNewDiplomacyCommand') or {}).get('clanDiploReqInfoCommand') or {}).get('cdrId')
    do('extra', 'LoginInitClanRequest', 'the old clan')
    do('extra', 'PayoutClanRequest', 'over the limit', amount=6000000, payoutUserId=extra)
    do('extra', 'PayoutClanRequest', 'to oneself', amount=1005, payoutUserId=extra, reason='thanks')
    n = first(offer('extra', 'war', 3, a))
    offer('extra', 'war again', 3, a)
    offer('main', 'treaty at war', 1, 555555)
    p.look('ships: at war')
    do('main', 'ClanDeleteDiploRequest', 'ask for peace', diploId=n)
    do('main', 'ClanDeleteDiploRequest', 'ask again', diploId=n)
    do('extra', 'ClanDeleteDiploRequest', 'agreed', diploId=n)
    p.look('ships: peace')
    n = first(offer('extra', 'war', 3, a))
    offer('main', 'peace', 0, 555555)
    n = p.last_offer('extra')
    do('extra', 'ClanEditDiploOfferRequest', 'peace', diploId=n, status='allow')
    offer('extra', 'offer before the end', 2, a)
    do('extra', 'DelClanRequest')
    do('extra', 'FoundClanRequest', 'taken name', clanTag='X', clanName='alpha')
    do('extra', 'FoundClanRequest', 'taken tag', clanTag='alp', clanName='Other')
    do('guest', 'FoundClanRequest', 'not enough credits', clanTag='POOR', clanName='Poor')
    do('main', 'LoginInitClanRequest')
    do('extra', 'ClanSearchNameTagRequest', lookup='lph')
    do('extra', 'ClanFilterSearchRequest', lookup='', range=20)
    do('extra', 'ClanFilterSearchRequest', 'other company', lookup='', range=20, factionType=3)
    do('extra', 'ClanListRequest', type=1)
    do('extra', 'ShowClanInfoRequest', clanId=a)
    do('extra', 'ShowClanInfoRequest', 'unknown', clanId=5)
    do('guest', 'ApplyClanRequest', 'other company', clanId=a, message='hello')
    do('guest', 'ApplyClanRequest', 'unknown', clanId=7, message='hello')
    do('main', 'EditClanInfoRequest', 'all companies', clanTag='ALP', clanName='Alpha', clanTS='ts.example', newFraction=0, recruitingStatus=1,
       recuritingInfo=2)
    do('main', 'EditClanInfoRequest', 'no name', clanTag='ALP', clanName='')
    do('main', 'EditClanInfoRequest', 'renamed', clanTag='ALF', clanName='Alfa', newFraction=0)
    do('main', 'EditClanInfoRequest', 'renamed again', clanTag='ALG', clanName='Alga', newFraction=0)
    ask = lambda who, note: do(who, 'ApplyClanRequest', note, clanId=a, message='let me in')['ApplyClanCommand']['applyId']
    n = ask('guest', 'first')
    do('guest', 'ApplyClanRequest', 'twice', clanId=a)
    do('guest', 'LoginInitClanRequest', 'applied')
    do('guest', 'DeleteClanApplyRequest', 'taken back', applyId=n)
    do('guest', 'DeleteClanApplyRequest', 'nothing', applyId=n)
    n = ask('guest', 'second')
    do('main', 'ClanApplyInfoListRequest')
    do('main', 'ApplyDeclineRequest', applyId=n)
    do('main', 'ApplyDeclineRequest', 'unknown', applyId=n)
    do('guest', 'LoginInitClanRequest', 'refused')
    do('main', 'ApplyAcceptRequest', applyId=ask('guest', 'third'))
    p.look('ships: one clan')
    do('guest', 'ApplyAcceptRequest', 'no right', applyId=1)
    do('guest', 'ClanApplyInfoListRequest', 'no right')
    do('main', 'ApplyAcceptRequest', 'second member', applyId=ask('extra', 'extra save'))
    for who, body in (('guest', 'no right'), ('main', ''), ('main', 'Welcome')):
        do(who, 'ClanAddNewsRequest', body, newsMessage=body)
    do('main', 'ClanNewsListRequest')
    do('main', 'ChangeClanDescriptionRequest', desc='New text')
    do('guest', 'ChangeClanDescriptionRequest', 'no right', desc='mine')
    for who, tax in (('main', 9), ('guest', 2), ('main', 5)):
        do(who, 'ChangeClanTaxRequest', str(tax), tax=tax)
    do('guest', 'ClanNewRankRequest', 'no right', newRank='Boss')
    for rank in ('', 'Officer', 'officer', 'Second'):
        do('main', 'ClanNewRankRequest', repr(rank), newRank=rank)
    ranks = {r['rankName']: r['rankId'] for r in do('main', 'ClanRankListRequest')['ClanRankListCommand']['ranks']}
    do('main', 'EditClanRanksRequest', ranks=[{'_': 'ClanRankInfoCommand', 'rankId': ranks['Officer'], 'rankName': 'Officers',
                                              'rights': ['news', 'payout', 'roundmail', 'nonsense', 'hiremember', 'firemember']}])
    do('main', 'EditClanMemberRequest', memberId=guest, rankId=ranks['Officer'])
    do('main', 'EditClanMemberRequest', 'unknown rank', memberId=guest, rankId=999)
    do('main', 'ClanDeleteRankRequest', deleteRankId=ranks['Second'])
    do('main', 'ClanDeleteRankRequest', 'unknown', deleteRankId=999)
    do('guest', 'ClanAddNewsRequest', 'as an officer', newsMessage='From the officer')
    do('extra', 'ClanSendAllMessageRequest', 'no right', subject='s', msgText='t')
    do('guest', 'ClanSendAllMessageRequest', subject='To all', msgText='Hello')
    do('main', 'ClanSendMessageRequest', 'no subject', toUserId=guest, msgText='x')
    do('main', 'ClanSendMessageRequest', toUserId=guest, subject='One', msgText='Only you')
    do('main', 'ClanSendMessageRequest', 'unknown', toUserId=77, subject='One', msgText='Only you')
    m = do('guest', 'ClanMessageListRequest')['ClanMessageListCommand']['messageList'][0]['messageId']
    do('main', 'ClanDeleteMessageRequest', 'not mine', messageId=m)
    do('guest', 'ClanDeleteMessageRequest', messageId=m)
    do('main', 'ClanDeleteAllMessageRequest')
    do('guest', 'ClanDeleteAllMessageRequest')
    do('main', 'PayoutClanRequest', 'too much', amount=99999999, payoutUserId=guest)
    do('main', 'PayoutClanRequest', 'over the limit', amount=6000000, payoutUserId=guest)
    do('main', 'PayoutClanRequest', amount=1000, payoutUserId=guest, reason='thanks')
    do('guest', 'PayoutClanRequest', 'to oneself', amount=500, payoutUserId=guest)
    do('extra', 'PayoutClanRequest', 'no right', amount=500, payoutUserId=extra)
    do('main', 'UserMessageSendRequest', 'to the clan', recipientType='clan', subject='Clan mail', body='To all of you')
    do('main', 'UserMessageSendRequest', 'to a pilot', recipientType='user', recipients=['guest'], subject='Mail', body='Hello there')
    do('main', 'UserMessageSendRequest', 'to nobody', recipientType='user', recipients=['Nobody'], subject='Mail', body='Hello there')
    do('main', 'CompanyHierarchyRequest')
    for kind in (12, 14, 15):
        do('main', 'HallOfFameTopRequest', str(kind), type=kind)
    do('main', 'ClanBattleStationInfoRequest')
    do('main', 'BattleStationHistoryListRequest', startIndex=3)
    do('main', 'ClanReportAdminRequest')
    do('main', 'InternalPilotBioRequest', userId=main)
    do('main', 'InternalPilotBioUpdateUserNameRequest', 'taken', userName='guest')
    do('main', 'InternalPilotBioUpdateUserNameRequest', 'new name', userName='Renamed')
    do('guest', 'LoginInitClanRequest', 'after the name')
    do('guest', 'DeleteClanMemberRequest', 'the leader', removeUserID=main)
    do('guest', 'DeleteClanMemberRequest', removeUserID=extra)
    do('main', 'LeaveClanRequest', 'the leader')
    do('guest', 'DeleteClanRequest', 'no right')
    b = do('extra', 'FoundClanRequest', 'second clan', clanTag='BET', clanName='Beta')['FoundClanCommand']['clanId']
    offer('guest', 'no right', 1, b)
    offer('main', 'own clan', 1, a)
    offer('main', 'unknown clan', 1, 5)
    offer('main', 'bad kind', 9, b)
    n = first(offer('main', 'alliance', 1, b))
    offer('main', 'again', 2, b)
    offer('extra', 'the other way', 2, a)
    do('main', 'ClanDeleteOpenDiploRequest', diploId=n, toClanId=b)
    n = first(offer('main', 'alliance', 1, b))
    do('extra', 'ClanEditDiploOfferRequest', 'deny', diploId=n, status='deny')
    n = first(offer('main', 'alliance', 1, b))
    do('extra', 'ClanEditDiploOfferRequest', 'allow', diploId=n, status='allow')
    offer('main', 'already', 2, b)
    p.look('ships: allies')
    do('main', 'AttackLaserRequest', 'an ally', targetId=extra)
    do('main', 'ClanDeleteDiploRequest', diploId=n)
    offer('extra', 'war without credits', 3, a)
    offer('main', 'end no war', 0, b)
    do('main', 'ChangeClanLeaderRequest', 'oneself', newLeaderId=main)
    do('main', 'ChangeClanLeaderRequest', newLeaderId=guest)
    do('main', 'ChangeClanTaxRequest', 'not the leader', tax=1)
    do('main', 'DeleteMyRankRequest')
    do('main', 'LeaveClanRequest')
    do('main', 'FoundClanRequest', 'just left', clanTag='NEW', clanName='New')
    do('main', 'ApplyClanRequest', 'just left', clanId=b)
    do('guest', 'ChangeClanFirmaRequest', 'same company', firma=2)
    do('extra', 'DeleteClanRequest')
    do('guest', 'ChangeClanFirmaRequest', 'done', firma=3)
    p.look('ships: the guest left for another map')
    do('main', 'ClanListRequest', type=0)


SCRIPT = script
SLOW = ('ChangeClanFirmaRequest',)
KEPT = ()              # more of the saves to compare
SETUP = None          # (main, extra save, guest): another comparison's own state
WHERE = [(12000, 6000), (12200, 6000), (12400, 6000)]         # main, extra save, guest


def side(kind, base, guest):
    r = F.Run(kind, base, guest)
    guest = r.guest = copy.deepcopy(guest)
    saves = {n: json.load(open(r.slot(n), encoding='utf8')) for n in ('main', 'second')}
    for i, (d, company, credits) in enumerate(((saves['main'], 1, 9000000), (saves['second'], 1, 2000000), (guest, 2, 100000))):
        d['pilot'].update(factionId=company, credits=credits, uridium=20000, honourPoints=4001 + i, ep=1000000 * (i + 1), level=8 + i)
        d['position'].update(mapId=1, x=WHERE[i][0], y=WHERE[i][1])
        d['quests'] = dict(d.get('quests') or {}, active={})
    # a one-pilot clan as older versions saved it, with a treasury
    saves['second']['clan'] = {'id': 555555, 'tag': 'OLD', 'name': 'Oldies', 'description': '', 'founded': '2026-01-02 03:04:05', 'treasury': 9000000,
                               'my_rank': 0, 'company': 1}
    if SETUP:
        SETUP(saves['main'], saves['second'], guest)
    for n, d in saves.items():
        json.dump(d, open(r.slot(n), 'w', encoding='utf8'))
    r.start(npc_aggression=2)      # no chance fight
    p = Play(r)
    try:
        join = {'version': 2, 'password': 'secret', 'key': F.GUEST_KEY, 'address': '127.0.0.1', 'profile': guest}
        d = F.call('POST', '/misafir/giris', join, True)[1]
        e = F.call('POST', '/local/add', {'key': F.KEY, 'record': 'second', 'route': r.slot('second')})[1]
        uids = {'main': saves['main']['pilot']['userId'], 'guest': d['uid'], 'extra': e['uid']}
        for i in uids.values():
            p.mask(i, 'id')
        p.sessions = {'main': F.LOCAL, 'guest': d['session'], 'extra': e['session']}
        for who, session in p.sessions.items():
            p.clients[who] = Client(session)
        end = time.time() + 40
        while time.time() < end and not all(c.ready for c in p.clients.values()):
            p.settle()
        p.settle(2)
        SCRIPT(p, uids)
        time.sleep(2.6)
        file = os.path.join(r.save, 'clans.json')
        if os.path.exists(file):
            p.steps.append(('clans.json', p.mask(json.load(open(file, encoding='utf8')))))
        q = '/misafir/profil?session=%s&key=%s&version=0&wait=0' % (d['session'], F.GUEST_KEY)
        for c in p.clients.values():
            c.s.close()
        time.sleep(1)
        end = {'guest': F.call('GET', q)[1]['profile']}
        for n in saves:
            end[n] = json.load(open(r.slot(n), encoding='utf8'))
        for n, d in end.items():
            keep = {k: d.get(k) for k in ('pilot', 'clan', 'clan_application_fees', 'account_history') + KEPT}
            keep['map'] = d['position']['mapId']
            p.steps.append(('save of %s' % n, p.mask(keep)))
        log = open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read().splitlines()
        if os.environ.get('MODE_DUMP'):
            open('%s.%s.log' % (os.environ['MODE_DUMP'], kind), 'w', encoding='utf8').write('\n'.join(log))
        want = re.compile(LOGGED, re.I)
        p.steps.append(('gs.log', p.mask([l[9:] for l in log if want.search(l) and 'connection closed' not in l and '->' not in l[9:12] and '<-' not in l[9:12]])))
    except Exception:
        print('%s, step %s\n%s' % (kind, p.steps[-1:], open(r.err.name).read()[-1500:]))
        print('\n'.join(open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read().splitlines()[-12:])[-3000:])
        raise
    finally:
        r.p.terminate()
        r.p.wait(10)
        r.err.close()
        F.shutil.rmtree(r.tmp, ignore_errors=True)
    return p.steps


def main():
    given = next((a[7:] for a in sys.argv if a.startswith('--side=')), None)
    if given:
        kind, base, guest, out = given.split('|')
        json.dump(side(kind, base, json.load(open(guest, encoding='utf8'))), open(out, 'w'))
        return 0
    tmp = tempfile.mkdtemp(prefix='lo_clan_')
    base, guest = F.make_save(tmp)
    gfile = os.path.join(tmp, 'guest.json')
    alone = ['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh']
    runs = []
    for kind in ('python', 'rust'):
        out = os.path.join(tmp, kind + '.json')
        cmd = [sys.executable, '-I', FILE] + sys.argv[1:5] + ['--side=%s|%s|%s|%s' % (kind, base, gfile, out)]
        runs.append((subprocess.Popen(alone + cmd), out))
    if any([p.wait() for p, _ in runs]):
        raise SystemExit('a side failed')
    a, b = ([(n, x) for n, x in json.load(open(out))] for _, out in runs)
    F.shutil.rmtree(tmp, ignore_errors=True)
    bad = 0
    text = lambda x: json.dumps(x, ensure_ascii=False, sort_keys=True, indent=1).splitlines()
    for (n, x), (_, y) in zip(a, b):
        same = x == y
        bad += not same
        if '--verbose' in sys.argv or not same:
            print('%s %s' % ('same' if same else 'DIFF', n))
        if not same:
            print('\n'.join('   ' + l for l in list(difflib.unified_diff(text(x), text(y), 'python', 'rust', lineterm='', n=2))[2:60]))
    print('%d steps, %d differences%s' % (len(a), bad, '' if len(a) == len(b) else ' (and %d steps in Rust)' % len(b)))
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
