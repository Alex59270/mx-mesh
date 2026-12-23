import json,statistics as st,datetime as d,collections,sys
P=lambda s:d.datetime.fromisoformat(s.replace('Z','+00:00'))
prs=json.load(open(sys.argv[1],encoding='utf-8'));iss=json.load(open(sys.argv[2],encoding='utf-8'))
by=collections.defaultdict(list)
for p in prs:
    m=(p['milestone'] or {}).get('title','(sans jalon)'); by[m].append(p)
print('jalon | PR | méd. lignes | méd. h créa->fusion | p90 h')
for m,l in sorted(by.items()):
    h=sorted((P(p['mergedAt'])-P(p['createdAt'])).total_seconds()/3600 for p in l)
    ln=[p['additions']+p['deletions'] for p in l]
    print(f"{m:16} {len(l):3} | {st.median(ln):6.0f} | {st.median(h):5.1f} | {h[max(0,int(len(h)*0.9)-1)]:6.1f}")
bug=[i for i in iss if any(x['name']=='bug' for x in i['labels'])]
print('issues',len(iss),'bug',len(bug),'fermées',sum(1 for i in iss if i['closedAt']))
print(collections.Counter((i['milestone'] or {}).get('title','-') for i in bug))
