"""Writes the lines OpenOrbit sends the client plugin for a world with changed recipes and upgrade levels (assembly.client_overrides,
upgrades.client_overrides), for crates/lo-game/tests/world_overrides.rs.

Usage: python3 -I gen_world_overrides.py <OpenOrbit checkout> <fixtures folder>
"""
import json, os, sys

oo, fixtures = (os.path.abspath(a) for a in sys.argv[1:3])
client = json.load(open(os.path.join(oo, 'server', 'data', 'client_items.json'), encoding='utf8'))
ups, items = client['upgrades'], client['items']
keys = [k for k in ups if not k.endswith('-cbs')][:3] + [k for k in ups if k.endswith('-cbs')][:1]
loot = next(l for l, v in items.items() if v.get('upgrade'))
recipes = list(json.load(open(os.path.join(oo, 'server', 'data', 'recipes.json'), encoding='utf8'))['recipes'].items())
part = next(iter(recipes[0][1]['parts']))
first, second = recipes[0][0], recipes[1][1]
classes = {keys[0]: {'max_level': len(ups[keys[0]]['levels']) + 4, 'growth': 1.35}, keys[1]: {'max_level': 500},
           keys[2]: {'max_level': 2, 'growth': 2.0}, keys[3]: {'max_level': 90}}
bonus = {loot: {items[loot]['upgrade'][0]['type']: 2.5, 'NO_SUCH_BONUS': 1}, 'no_such_item': {'X': 3}}
world = {'name': 'overrides', 'patches': {
    'upgrades': dict([('/classes/' + k, v) for k, v in classes.items()] + [('/bonus/' + k, v) for k, v in bonus.items()]),
    'recipes.json': {'/recipes/%s/duration_sec' % first: 12, '/recipes/%s/parts' % first: {part: 7},
                     '/recipes/recipe_of-this-world': dict(second, custom=True)}}}
path = os.path.join(fixtures, 'world_overrides.world.json')
json.dump(world, open(path, 'w', encoding='utf8'), indent=1)
os.environ['OO_WORLD'] = path
sys.path.insert(0, os.path.join(oo, 'server'))
os.chdir(os.path.join(oo, 'server'))
import assembly as ASM  # noqa: E402
import upgrades as UPG  # noqa: E402

out = [f['message'] for _, f in ASM.client_overrides() + UPG.client_overrides()]
json.dump(out, open(os.path.join(fixtures, 'world_overrides.json'), 'w', encoding='utf8'), indent=0)
print('%d lines' % len(out))
