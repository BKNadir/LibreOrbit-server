"""Writes crates/lo-bots/tests/data/personality.json: rosters, names, moods, memories and habits of OpenOrbit's bot/personality.py and
bot/name_style.py with known seeds.

Usage: python3 -I gen_personality.py <OpenOrbit> > personality.json"""
import json, os, random, sys, types

sys.dont_write_bytecode = True
SERVER = os.path.join(os.path.abspath(sys.argv[1]), 'server')
sys.path.insert(0, SERVER)
import bot.personality as PS, bot.name_style as NS
from bot.language_data import CODES

out = {}
special = [dict(name='Mine', company=2, archetype='leader', lang='fr'), dict(name='Other'), dict(name='taken')]
pool = {'de': ['Klaus', 'Straße', 'Jürgen', 'taken'], 'pl': ['Zbyszek'], 'fr': []}
asks = [dict(seed='pack-%s' % c, count=60, lang=c) for c in CODES + ('mixed',)]
asks += [dict(seed='a', count=7, company_distribution=(3, 0, 1)), dict(seed='b', count=5, company_distribution=(0, 0, 0)),
         dict(seed='c', count=40, lang='en', name_lang='ru', special=special, existing=['TAKEN']),
         dict(seed='d', count=30, pool=pool, existing=['Taken']), dict(seed='e', count=2, special=special), dict(seed='f', count=400)]
out['rosters'] = [[a, PS.generate_roster(**a)] for a in asks]
r = random.Random('style')
names = [x['name'] for _, l in out['rosters'] for x in l] + ['Straße', 'İstanbul', 'ΣΑΣ', '-»Ajαх«-', 'Żółw', 'ﬁn', 'ab', '①②③x']
out['plain'] = [[n, NS.plain(n), NS.is_case_safe(n)] for n in names]
out['mentioned'] = []
for i in range(300):
    n = r.choice(names)
    m = r.choice(['hey %s come', '%s', 'x%sx', '%s!', 'hello %s_', 'hi  %s77 gg']) % r.choice([n, NS.plain(n), n.upper(), r.choice(names)])
    out['mentioned'].append([n, m, NS.is_mentioned(n, m)])
out['decorated'] = [[n, l, t, NS.decorate(n, random.Random('%s%d' % (n, i)), l, t)] for i in range(60) for n, l, t in
                    [(r.choice(['DarkHunter_77', 'ajax', 'ALFA', 'Shchuka99', 'a.b-c']), r.choice(['ru', 'en', 'de']), r.choice([None, 'ABC', '']))]]
moods = []
m = PS.Mood({'anger': 0.4, 'morale': 0.1}, 1000.0)
t = 1000.0
for i in range(200):
    t += r.choice([0, 1, 30, 900, 7200]); m.update(t)
    k, v = r.choice(PS.EMOTIONS), round(r.uniform(-0.6, 0.6), 2)
    m.it(**{k: v}); moods.append([t, k, v, m.save()])
out['moods'] = moods
mem, t, log = PS.Memory(), 5000.0, []
for i in range(500):
    t += r.choice([1, 60, 5000]); n = r.choice(['Ann', 'ann', 'Bob', '', ' ', 'P%d' % r.randint(1, 90)]); k = r.choice(list(PS.EVENTS) + ['other'])
    x = r.choice([1.0, 0.5, 3.0]); d = mem.event(n, k, t, x)
    log.append([t, n, k, x, d, mem.relation('ANN', t), mem.count('Bob', 'chat')])
out['memory'] = [log, mem.d, mem.grudges(-0.05, t), mem.allies(0.05, t)]
habits = []
for x in out['rosters'][-1][1][:120]:
    p = json.loads(json.dumps(x['personality'])); p['_name'] = x['name']
    habits.append([x['name'], p['archetype'], p['habit'], PS.timezone(p), PS.taste(p), [PS.online_tendency(p, h) for h in range(24)],
                   PS.session_min(p, random.Random(x['name']))])
out['habits'] = habits
scores = [[['k%d' % i, round(r.random(), 3)] for i in range(r.randint(0, 6))] + [r.choice([0, 0.05, 0.3, 2])] for _ in range(200)]
out['picks'] = [[s[:-1], s[-1], PS.softmax_pick(s[:-1], s[-1], random.Random('p%d' % i))] for i, s in enumerate(scores)]
print(json.dumps(out, ensure_ascii=False, separators=(',', ':')))
