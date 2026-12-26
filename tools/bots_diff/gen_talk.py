"""Writes crates/lo-bots/tests/data/talk.json: OpenOrbit's bot/talk (a persona's habits, its lines for every act of every language, what it
reads in them and in players' messages, its answers about the game) and bot/speech.py's requests, with the same seeds.

Usage: python3 -I gen_talk.py <OpenOrbit> [--full] > talk.json   (--full: more lines; name the file in BOTS_TALK)"""
import json, os, random, sys, tempfile
from types import SimpleNamespace as NS_

sys.dont_write_bytecode = True
os.environ['OO_LOG_DIR'] = os.environ['TMPDIR'] = tempfile.mkdtemp()
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
from bot import admin_warnings as AW, llm as LLM, moderation as MOD, name_style as NS, personality as PR, speech as SPC
from bot.talk import dialog as DG, facts as FA, grammar as G, knowledge as KN, lexicon as LX, nlu as NLU, persona as PE, style as ST

FULL = '--full' in sys.argv
R = random.Random('talk')
SLOTS = dict(map='2-3', map1='4-4', maps='1-2, 1-3', name='Kasirga.1907', ship='goliath', level=12, item='LF-3', item2='B02', alien='lordakia',
             company='EIC', tag='WLF', clan='Dark Wolves', age=23, city='İzmir', city_from='Berlin', since=2015, years=11, job='garson', n=5, pct=20,
             price='10k uri', src='epsilon', src2='alfa', gate='zeta', gates='alfa, beta', uri='2k', cr='1m', xp='10k', recipe='20 prometium',
             bonus='+5% x', event='Fiesta', kills=4, point='B', box='pirate', home='1-1', who='Boss')
MESSAGES = '''selam millet|hi all|sa|hey guys how are you|are you a bot?|bot musun sen|5-3 anyone?|on 5-3 now|come to 2-3|2-1e gelsene|gel buraya
lf4 nasıl alınır|x4 kaç uri|4-4e kaçta girilir|how much is x4|where can i get havoc|havok nereden|hercules ne veriyor|what does hercules give|price of iris?
apis nasıl yapılır|how do i get zeus|promerium nasıl yapılır|where to sell ore|prometium kaça satılıyor|seprom?|where is endurium|xenomit nerde
alfa kapısı ne veriyor|how many parts for zeta|kronos gate parts|best formation?|heart formation price|what does moth formation do|formasyon hangisi
klan nasıl kurulur|how to get rank|honor nasıl kasılır|skylab nedir|season pass price|season pass nedir|level 12 kaç xp|xp for level 9?
where are the lordakia|streuner nerede|boss nerde|how much uri does a cubikon give|goliath worth it?|goli mi venge mi|lf3 or lf2|best ship?
what ship should i buy at level 8|after bigboy what|how old are you|kaç yaşındasın|nerelisin|where are you from|what are you doing|ne yapıyorsun|naber
need fillers for hades|lf low|kapı için adam lazım|lf2m zeta|help me with a quest|görevde yardım|help!!|yardım edin saldırıyorlar|help me on 3-1
group?|grup kuralım mı|anyone recruiting?|klan arıyorum|add me|arkadaş olalım|fight me 1v1|kapışalım|pm me|özelden yaz|follow me|where are you
where are you from|noob|you are trash|SİKTİR|thx mate|sağol|GG|wp|lol|LOL LOL|hahaha|asdfghj|sjsjsj|xd|5-3 cok kalabalık|kys|ölsene|arkadaşım olsene
any bots here?|ez farm|visit www.example.com|discord.gg/abc|stop spamming|son kez uyarıyorum|dont worry guys|stop killing newbies|kutu çalmayın|warning
u sure?|why?|neden|iyi mi?|nobody came|anyone coming?|anyone like fries?|kolay gelsin|gl hf|brb|back|bye all|good night|geldim|im new here|yeniyim
lag var mı|server lag|uridium nasıl kasılır|how to get uri fast|çok sıkıldım|uykum var|okulda mısın|hangi şirket iyi|which company is best|mmo sucks
wo sind die lordakia|wie alt bist du|was kostet x4|hallo zusammen|bist du ein bot|hilfe 2-2|¿dónde están los lordakia?|cuántos años tienes|hola a todos
où sont les lordakia|salut tout le monde|combien coûte x4|gdzie są lordakie|cześć wszystkim|ile kosztuje x4|onde ficam os lordakia|quanto custa x4|oi galera
где лордакии|сколько стоит x4|привет всем|ты бот?|помогите 3-2|как получить lf4|delta force|elif naber|kasirga gel|AlphaHammer are you there|leo
ТЫ НУБ|ストロング|İYİ OYUNLAR|IRIS KAÇ|ÇOK İYİ|gümüş ışık|LF-04|lf 3 mp1|1x3 2/4 5-bl 6-1 11-2|12 345 6789 12345|unstable lf4|lf4 hp|b02|7900||?|...'''
MESSAGES = [m for line in MESSAGES.split('\n') for m in line.split('|')]
NAMES = ['elifkasirga', '==Kasirga_tr==', 'AlphaHammer16', 'DarkHunter', '-»Ajαх«-', 'Yalniz_Akinci']


def row(m):
    return dict(lang=m.lang, acts=sorted(m.acts), topics=sorted(m.topics), kind=m.qtype, main=m.main, topic=m.topic,
                flags=''.join('1' if x else '0' for x in (m.question, m.you, m.all, m.me, m.after, m.sure, m.fav, m.want, m.laugh)),
                entities=m.entities, asked=sorted(m.fq), maps=m.maps, ships=m.ships, lasers=m.lasers, aliens=m.aliens, companies=m.companies,
                numbers=m.numbers, names=m.names)


def message(text):
    kind, game_map = SPC.intent(text)
    link = bool(MOD._LINK.search(text))
    insult = LLM.harmful(text) or SPC.intent(MOD._NOT_INSULT.sub(' ', text))[0] == 'insult'
    return dict(text=text, read=row(NLU.read(text, NAMES)), intent=kind, map=game_map, link=link, insult=insult, warning=sorted(AW.topics(text)))


bots, said = [], []
langs = sorted(LX.DATA)
for i, lang in enumerate(langs * (6 if FULL else 2)):
    name = ['Elif%d', 'Dark_Hunter%d', '-»Ajαх%d«-', 'Мороз%d'][i % 4] % i
    p = PR.generate_personality(random.Random('p%d' % i))
    p['lang'] = lang
    b = NS_(name=name, uid=100 + i, k={'personality': p}, r=random.Random(i), level=[3, 12, 7][i % 3], company=1 + i % 3)
    pe = PE.of(b)
    bots.append(dict(
        name=name, seed=i, level=b.level, company=b.company, personality={k: p[k] for k in ('lang', 'style', 'traits')},
        persona=dict(case=pe.case, punct=pe.punct, qmark=pe.qmark, emoji=pe.emoji, error=pe.error, fix=pe.fix, ascii=pe.ascii, elong=pe.elong,
                     verbose=pe.verbose, split=pe.split, cps=pe.cps, english=pe.english, abbreviations=[list(x) for x in pe.abbreviations.items()],
                     bio={k: pe.bio[k] for k in ('age', 'occ', 'job', 'city', 'city_from', 'since', 'returning')},
                     opinion=pe.opinion_of('goliath', (1, 2, 3)), nick=KN.nick('goliath', pe), short=DG.short_name('DarkWolf_77', pe)),
        lines=[], facts=[]))
    out = bots[-1]
    acts = sorted((LX.DATA[lang]).get('acts', {}))
    acts = acts if FULL else acts[i // len(langs)::2]
    f = KN.add_suffixes(dict(SLOTS), lang, pe)
    for act in acts:
        ex = G.Expander(f, lambda c: pe.pick(c, lang, b.r), lambda n: b.r.choice(LX.act(lang, n)) if LX.act(lang, n) else None, b.r, opt=0.5)
        text = ex.run(b.r.choice(LX.act(lang, act)))
        text = G.tidy(text) if text else None
        lines = ST.messages(text, pe, b.r, question=act.startswith('ask'), protect=[v for v in f.values() if isinstance(v, str)]) if text else None
        out['lines'].append([act, text, lines, b.r.randrange(1000)])       # the last: the draws are at the same point
        if lines and (FULL or len(out['lines']) % 4 == 0):
            said.append(' '.join(lines))
    y = NS_(name_index={'asker': NS_(company=b.company, level=9)})
    for text in MESSAGES:
        k = FA.answer(y, b, NLU.read(text), 'Asker', lang)
        if k:
            out['facts'].append([text, k[0], {a: str(v) for a, v in sorted(k[1].items()) if v is not None and v != ''}])

aliens = {'%s %d' % (a, c): KN.alien_maps(a, c) for a in list(NLU.ALIEN_ALIAS) for c in (1, 2, 3)}
words = ['2-3', '2-6', '4-4', '1-1', '2015', '2016', '2020', '2040', '1-8', '100', '3000', '0', '5-2', 'Ankara', 'Rize']
json.dump(dict(slots={k: str(v) for k, v in SLOTS.items()}, names=NAMES, bots=bots, messages=[message(t) for t in MESSAGES + said], aliens=aliens,
               grind={'%d %d' % (c, l): FA.grind_maps(c, l) for c in (1, 2, 3) for l in range(1, 22)},
               turkish=[[w, s] + [KN.tr_suffix(w, c, s) for c in ('loc', 'abl', 'dat')] for w in words for s in ("'", '', ' ')],
               amounts=[[n, FA.fmt(n)] for n in (0, 5, 999, 1000, 1500, 10000, 12345, 999999, 1080000, 25000000, 2.5)]),
          sys.stdout, ensure_ascii=False, separators=(',', ':'))
