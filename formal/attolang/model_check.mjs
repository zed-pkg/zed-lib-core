// Finite graph document/edge atomic-admission reference, NOT a DB refinement.
import assert from 'node:assert/strict';
const init={document:false,edges:false,digest:false,committed:false,sealed:false,mutated_after_seal:false};
const actions=['validate_document','normalize_edges','check_digest','commit','seal','try_mutate'];
const key=s=>JSON.stringify(s);
function step(s,a){
 if(s.sealed)return s;
 if(a==='validate_document')return {...s,document:true};
 if(a==='normalize_edges')return {...s,edges:true};
 if(a==='check_digest')return {...s,digest:true};
 if(a==='commit'&&s.document&&s.edges&&s.digest)return {...s,committed:true};
 if(a==='seal'&&s.committed)return {...s,sealed:true};
 return s;
}
const safe=s=>(!s.committed||(s.document&&s.edges&&s.digest)) &&
 (!s.sealed||s.committed) && !s.mutated_after_seal;
function verify(next){
 const seen=new Map([[key(init),init]]),q=[init];
 for(let i=0;i<q.length;i++)for(const a of actions){
  const s=q[i],n=next(s,a);
  assert.ok(safe(n),`unsafe ${a}: ${key(n)}`);
  assert.ok(!s.sealed||key(n)===key(s),'post-seal mutation');
  if(!seen.has(key(n))){assert.ok(seen.size<128,'state bound');seen.set(key(n),n);q.push(n);}
 }
 return [...seen.values()];
}
const states=verify(step);
assert.equal(states.length, 10);
assert.equal(states.filter(s => s.committed).length, 2);
assert.equal(states.filter(s => s.sealed).length, 1);
for (const omitted of ['document', 'edges', 'digest']) {
  assert.throws(() => verify((s, a) => {
    const relaxed = ['document', 'edges', 'digest'].every(k => k === omitted || s[k]);
    return a === 'commit' && relaxed ? {...s, committed:true} : step(s, a);
  }), /unsafe commit/);
}
assert.throws(() => verify((s, a) =>
  a === 'seal' ? {...s, sealed:true} : step(s, a)), /unsafe seal/);
assert.throws(() => verify((s, a) =>
  s.sealed && a === 'try_mutate' ? {...s, altered:true} : step(s, a)), /post-seal mutation/);
console.log(`model=graph_commit_admission states=${states.length} negative_controls=5 status=PASS scope=abstract`);
