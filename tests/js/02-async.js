let L=[];const sleep=()=>new Promise(r=>queueMicrotask(r));
Promise.resolve().then(()=>L.push('p1')).then(()=>L.push('p2'));(async()=>{L.push('a1');await null;L.push('a2')})();queueMicrotask(()=>L.push('m'));L.push('sync');
(async()=>{
 for(let i=0;i<5;i++)await sleep();t('order',()=>L,['a1','sync','p1','a2','m','p2']);
 let r=[];try{await Promise.reject(new Error('x'))}catch(e){r.push(e.message)}finally{r.push('f')}t('await throw',()=>r,['x','f']);
 const v=await Promise.all([1,Promise.resolve(2),{then(r){r(3)}}]);t('all',()=>v,[1,2,3]);const s=await Promise.allSettled([1,Promise.reject(2)]);t('settled',()=>s,[{status:'fulfilled',value:1},{status:'rejected',reason:2}]);
 const c=await Promise.race([sleep().then(()=>1),new Promise(()=>{})]);const a=await Promise.any([Promise.reject(1),Promise.resolve(7)]);const e=await Promise.any([Promise.reject(1)]).catch(e=>e.errors);t('race any',()=>[c,a,e],[1,7,[1]]);
 async function*g(){try{yield 1;const x=yield Promise.resolve(2);yield x}finally{r.push('ag')}}r=[];for await(const x of g()){r.push(x);if(x===2)break}for await(const x of [Promise.resolve(5),6])r.push(x);t('for await',()=>r,[1,2,'ag',5,6]);
 const it=g();const q=await Promise.all([it.next(),it.next(),it.next('z'),it.next()]);t('agen queue',()=>q,[{value:1,done:false},{value:2,done:false},{value:'z',done:false},{value:undefined,done:true}]);
 async function*d(){const x=yield*g();yield 9}r=[];for await(const x of d())r.push(x);t('agen star',()=>r,[1,2,undefined,'ag',9]);
 class T{async m(){return this.v}v=4;static async s(){return 5}}const o={async f(x){return x*2}};const w=[await new T().m(),await T.s(),await o.f(2),await(async x=>x)(6)];t('async methods',()=>w,[4,5,4,6]);
 const f=await Promise.resolve(1).finally(()=>2);const h=await Promise.reject(1).catch(x=>x+1);t('finally',()=>[f,h],[1,2]);const {promise,resolve}=Promise.withResolvers();resolve(3);const z=await promise;t('withRes',()=>z,3);
 const deep=async n=>n?await deep(n-1):0;const dd=await deep(500);t('deep',()=>dd,0);class P extends Promise{}const pp=P.resolve(1).then(x=>x);t('subclass',()=>pp instanceof P,true);let ar=[];for(let i=0;i<3;i++){const j=await i;ar.push(()=>j+i)}t('closures',()=>ar.map(f=>f()),[0,2,4]);
 let big=[];for(let i=0;i<300000;i++){big.push({i,s:'k'+i});if(big.length>1000)big=[]}t('gc',()=>big.every(x=>x.s==='k'+x.i),true);
 print('02-async: '+N+' проверок, провалов '+F);if(F)throw new Error('провалы');
})();
