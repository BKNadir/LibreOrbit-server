"""Writes crates/lo-game/tests/data/cargo.json: OpenOrbit's own answers of refine_ores and cargo_take. Usage: gen_fixture.py <OpenOrbit> > cargo.json"""
import sys,random,json,os
os.chdir(sys.argv[1]+'/server'); sys.path.insert(0,'.')
import player_profile as PF
R=[(4,{0:20,1:10}),(5,{1:10,2:20}),(6,{3:1,4:10,5:10})]
r=random.Random(5); out=[]
for i in range(200):
    cargo={t:r.randint(0,200) for t in r.sample([0,1,2,3,4,5,8],r.randint(0,4))}
    want={t:r.choice((0,r.randint(1,60),r.randint(1,1500))) for t in r.sample([0,1,2,3,4,5,8],r.randint(1,5))}
    cap=r.choice((0,100,400,1000,4000)); ref=r.random()<.6
    take=PF.cargo_take(dict(cargo),dict(want),cap,R if ref else ())
    after,made=PF.refine_ores(dict(want),R)
    out.append(dict(cargo=cargo,want=want,capacity=cap,refine=ref,take=take,after=after,made=made))
print('[\n'+',\n'.join(json.dumps(x) for x in out)+'\n]')
