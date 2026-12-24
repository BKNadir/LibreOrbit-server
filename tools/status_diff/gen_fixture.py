"""Writes crates/lo-game/tests/fixtures/status_effects.json from OpenOrbit's status_effects.py.

Usage: python3 -I gen_fixture.py <OpenOrbit checkout> <LibreOrbit root>
"""
import json, os, sys

oo, root = (os.path.abspath(a) for a in sys.argv[1:3])
sys.path.insert(0, os.path.join(oo, 'server'))
os.chdir(os.path.join(oo, 'server'))
import status_effects as SE  # noqa: E402

now = 1000.0
e = SE.Effects()
e.add('slow', 10, 0.3, 'a', now)
e.add('infection', 20, 1.0, 'b', now)
e.add('frozen', 5, 1.0, 'c', now)
e.add('hit', 10, 0.4, 'h1', now)
e.add('hit', 10, 0.7, 'h2', now)
e.add('shield_damage_taken', 10, 1.5, 'x', now)
e.add('shield_damage_taken', 10, 2.0, 'y', now)
e.add('damage_bonus', 10, 0.05, 'd1', now)
e.add('damage_bonus', 10, 0.1, 'd2', now)
e.add('speed_limit', 10, 120, 'l1', now)
e.add('speed_limit', 10, 200, 'l2', now)
e.add('skill', 10, {'mirror': 1, 'mods': {'laser': 0.1, 'max_speed': 100}}, 's1', now)
e.add('skill', 10, {'mods': {'laser': 0.05, 'rocket': 0.02}}, 's2', now)
e.add('speed_up', 10, 1800, 'u', now)
e.add('weakness', 10, 0.1, 'w', now)
e.add('poison', 20, 5, None, now, increase=2, max_count=9, next=now, remaining=8)
e.add('immune_until', 10, 1, 'i', now)

at = 1001.0
q = {
    'slow': e.slow(at), 'frozen': e.frozen(at), 'accuracy': e.accuracy_loss(at),
    'shield': e.shield_damage(at), 'bonus': e.damage_bonus(at), 'immune': e.invulnerable(at),
    'cap': e.speed_cap(at), 'mirror': e.ability('mirror', at), 'nope': e.ability('nope', at),
    'factor': e.speed_factor(at), 'mods': e.mods(at), 'skills': len(e.get('skill', at)),
}
poison = [e.poison_due(t) for t in (now, now + 0.5, now + 1, now + 2)]
expired = sorted(e.expired(now + 6))
e.remove('hit')
after_kind = {'accuracy': e.accuracy_loss(at)}
e.remove(None, 'a')
after_source = {'slow': e.slow(at), 'factor': e.speed_factor(at)}
held = SE.Effects()                      # Aurum cannon: no movement, but not frozen
held.add('immobile', 3, 1.0, 'aurum', now)
held = {'frozen': held.frozen(at), 'immobile': held.immobile(at), 'factor': held.speed_factor(at), 'mods': held.mods(at),
        'later': held.speed_factor(now + 4)}
out = {'held': held, 'queries': q, 'poison': poison, 'expired': expired,
       'after_kind': after_kind, 'after_source': after_source}
path = os.path.join(root, 'crates', 'lo-game', 'tests', 'fixtures', 'status_effects.json')
with open(path, 'w', encoding='utf8', newline='\n') as fh:
    json.dump(out, fh, ensure_ascii=False, indent=1)
print('wrote', path)
