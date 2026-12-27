let N=0,F=0;
function show(v){try{return typeof v==='string'?JSON.stringify(v):typeof v==='function'?'fn':typeof v==='symbol'||typeof v==='bigint'?String(v)+(typeof v==='bigint'?'n':''):Object.is(v,-0)?'-0':(v&&typeof v==='object')?JSON.stringify(v,(k,x)=>typeof x==='bigint'?x+'n':x===undefined?'__u':x):String(v)}catch(e){return 'ERR '+e}}
function t(name,f,want){N++;let g;try{g=f()}catch(e){g='!'+(e&&e.name)+(want&&String(want).includes(':')?':'+e.message:'')}
 if(show(g)!==show(want)){F++;print('ПРОВАЛ '+name+': '+show(g)+' ≠ '+show(want))}}
t('num',()=>[1+2,7%3,-7%3,2**10,5/2,0.1+0.2,1e21,1e-7,123456789012345680000,0xff,0b11,0o17,1_000],[3,1,-1,1024,2.5,0.30000000000000004,1e21,1e-7,123456789012345680000,255,3,15,1000]);
t('numstr',()=>[1e21+'',1e-7+'',123456789012345680000+'',0.000001+'',-1.5+'',1/3+'',5e-324+'',1.7976931348623157e308+''],["1e+21","1e-7","123456789012345680000","0.000001","-1.5","0.3333333333333333","5e-324","1.7976931348623157e+308"]);
t('bit',()=>[5&3,5|3,5^3,~5,1<<31,-1>>>0,-8>>1,2**32>>0,(2**32+5)|0],[1,7,6,-6,-2147483648,4294967295,-4,0,5]);
t('str',()=>['a'+1+2,1+2+'a','x'+null+undefined+true,`a${1+1}b${'c'}`,'\x41\u0042\u{43}\n'.length,'привет'.length,'😀'.length],['a12','3a','xnullundefinedtrue','a2bc',4,6,2]);
t('eq',()=>[1=='1',null==undefined,null==0,NaN==NaN,[]=='',[1]==1,'a'<'b','10'<'9',10<'9',null>=0,undefined==0],[true,true,false,false,true,true,true,true,false,true,false]);
t('typeof',()=>[typeof 1,typeof 'a',typeof undefined,typeof null,typeof {},typeof t,typeof Symbol(),typeof 1n,typeof zzz],['number','string','undefined','object','object','function','symbol','bigint','undefined']);
t('prec',()=>[2+3*4,(2+3)*4,2**3**2,-(2**2),1+2+3-4*2/2,1<2==true,1||0&&0,!0+1,typeof 1+1,5-3-1,100/10/5,3>2>1],[14,20,512,-4,2,true,1,2,'number1',1,2,false]);
t('nullish',()=>[null??1,0??1,undefined?.a,null?.a.b.c,({a:{b:2}}).a?.b,({}).x?.(),({f(){return 3}}).f?.()],[1,0,undefined,undefined,2,undefined,3]);
t('optcall',()=>{let o={a:null,f(){return this===o}};return [o.a?.[1],o?.f(),o?.['f'](),(o?.f)(),delete o?.zz]},[undefined,true,true,true,true]);
t('assign ops',()=>{let a=1;a+=2;a*=3;a-=1;a/=2;a%=3;a**=3;a<<=2;a|=1;let b=null;b??=5;b&&=6;b||=7;let o={x:1};o.x+=5;o['x']*=2;o.y??=9;return [a,b,o.x,o.y]},[5,6,12,9]);
t('incdec',()=>{let a=1,o={x:1},r=[a++,++a,a--,--a,o.x++,++o['x'],o.x--];return r.concat(a,o.x)},[1,3,3,1,1,3,3,1,2]);
t('incstr',()=>{let a='5';let b=a++;return [a,b,typeof b]},[6,5,'number']);
t('if/loops',()=>{let s=0;for(let i=0;i<10;i++){if(i==3)continue;if(i==8)break;s+=i}let j=0;while(true){if(++j>5)break}do{j++}while(j<10);return [s,j]},[25,10]);
t('labels',()=>{let r=[];a:for(let i=0;i<3;i++){for(let j=0;j<3;j++){if(j==1)continue a;if(i==2)break a;r.push([i,j])}}b:{r.push('x');break b;r.push('y')}return r},[[0,0],[1,0],'x']);
t('switch',()=>{let r=[];for(const x of [1,2,3,'1']){switch(x){case 1:r.push('one');case 2:r.push('two');break;default:r.push('def');case 9:r.push('nine')}}return r},['one','two','two','def','nine','def','nine']);
t('switch lex',()=>{switch(1){case 0:let a=1;case 1:a=2;return a}},'!ReferenceError');
t('switch closure',()=>{let f=[];for(let i=0;i<2;i++)switch(i){case 0:{let z=i;f.push(()=>z);break}case 1:let q=i+10;f.push(()=>q);break}return f.map(g=>g())},[0,11]);
t('closure loop',()=>{let f=[];for(let i=0;i<3;i++)f.push(()=>i);for(var k=0;k<3;k++)f.push(()=>k);return f.map(g=>g())},[0,1,2,3,3,3]);
t('closure loop mod',()=>{let f=[];for(let i=0;i<3;i++){f.push(()=>i);i+=0}for(const x of [7,8])f.push(()=>x);for(const k in {a:1,b:2})f.push(()=>k);return f.map(g=>g())},[0,1,2,7,8,'a','b']);
t('tdz',()=>{x;let x=1},'!ReferenceError'); t('tdz closure',()=>{let f=()=>y;f();let y=1},'!ReferenceError'); t('const',()=>{const c=1;c=2},'!TypeError'); t('tdz typeof',()=>{typeof q;let q},'!ReferenceError');
t('hoist',()=>{let r=[typeof f,typeof v];function f(){}var v=1;{function g(){return 5}}return r.concat(g())},['function','undefined',5]);
t('hoist block',()=>{let r=typeof h;if(true){function h(){return 1}}return [r,h()]},['undefined',1]);
t('shadow',()=>{let a=1;{let a=2;{let a=3}a++}return a},1);
t('args',()=>{function f(a,b=a+1,...c){return [a,b,c,arguments.length]}return [f(1),f(1,2,3,4),f(1,undefined,5),f.length]},[[1,2,[],1],[1,2,[3,4],4],[1,2,[5],3],1]);
t('arguments',()=>{function f(){let g=()=>arguments[0];return [g(),[...arguments].length,typeof arguments.callee,Object.prototype.toString.call(arguments)]}return f(9,8)},[9,2,'function','[object Arguments]']);
t('this',()=>{let o={f(){return this===o},g:()=>typeof this,h:function(){return (()=>this===o)()}};let f=o.f;return [o.f(),o.h(),f()]},[true,true,false]);
t('strict this',()=>{'use strict';function f(){return this}return f()},undefined);
t('destr',()=>{let {a,b:{c=5,...r},...z}={a:1,b:{d:2,e:3},x:9,y:8};let [p,,q=7,...s]=[1,2,undefined,4,5];return [a,c,r,z,p,q,s]},[1,5,{d:2,e:3},{x:9,y:8},1,7,[4,5]]);
t('destr assign',()=>{let a,b,o={};[a,b]=[1,2];[a,b]=[b,a];({a:o.x,b:o['y'],...o.z}={a:3,b:4,c:5});[o.p=6]=[];return [a,b,o]},[2,1,{x:3,y:4,z:{c:5},p:6}]);
t('destr params',()=>{let f=({a=1,b}={},[c]=[3])=>[a,b,c];return [f(),f({b:2},[4])]},[[1,undefined,3],[1,2,4]]); t('destr null',()=>{let {a}=null},'!TypeError'); t('destr computed',()=>{let k='x';let {[k]:v,[k+'y']:w=2}={x:1};return [v,w]},[1,2]);
t('destr iter close',()=>{let c=0;let it={[Symbol.iterator](){return {next(){return {value:1,done:false}},return(){c++;return {}}}}};let [a,b]=it;for(let x of it)break;try{for(let x of it)throw 1}catch(e){}return [a,b,c]},[1,1,3]);
t('spread',()=>{let f=(...a)=>a;return [f(...[1,2],3,...'ab'),[...[1],...new Set([2,3])],{...{a:1},b:2,...null,...'hi'},Math.max(...[1,5,3])]},[[1,2,3,'a','b'],[1,2,3],{0:'h',1:'i',a:1,b:2},5]);
t('getset',()=>{let o={_a:1,get a(){return this._a},set a(v){this._a=v*2},['x'+1]:5,'y z':6,3:7};o.a=5;return [o.a,o.x1,o['y z'],o[3],Object.keys(o)]},[10,5,6,7,['3','_a','a','x1','y z']]);
t('try',()=>{let r=[];let f=()=>{try{r.push(1);return 'a'}finally{r.push(2)}};r.push(f());let g=()=>{try{throw 1}catch(e){return e+1}finally{r.push(3)}};r.push(g());let h=()=>{for(;;){try{return 1}finally{break}}return 5};r.push(h());let k=()=>{try{return 1}finally{return 2}};r.push(k());return r},[1,2,'a',3,2,5,2]);
t('try nested',()=>{let r=[];try{try{throw new Error('x')}finally{r.push('f')}}catch({message}){r.push(message)}for(let i=0;i<3;i++){try{if(i==1)continue;r.push(i)}finally{r.push('z'+i)}}return r},['f','x',0,'z0','z1',2,'z2']);
t('try scope',()=>{let r=[];for(let i=0;i<2;i++){try{let q=i;r.push(()=>q);if(i)break}finally{let w=i*10;r.push(()=>w)}}return r.map(f=>f())},[0,0,1,10]);
t('throw types',()=>{let r=[];for(const f of [()=>null.x,()=>undefined.foo(),()=>zz,()=>({}).x(),()=>new 5,()=>{null.a=1}])try{f()}catch(e){r.push(e.name+': '+e.message)}return r},["TypeError: Cannot read properties of null (reading 'x')","TypeError: Cannot read properties of undefined (reading 'foo')","ReferenceError: zz is not defined","TypeError: x is not a function","TypeError: number is not a constructor","TypeError: Cannot set properties of null (setting 'a')"]);
t('class',()=>{class A{x=1;#p=2;static s=3;static #sp=4;constructor(y){this.y=y}get p(){return this.#p}set p(v){this.#p=v}#m(){return this.#p*10}m(){return this.#m()}static st(){return A.#sp}has(o){return #p in o}}
 class B extends A{z=this.y+1;constructor(){super(5);this.w=this.z}m(){return super.m()+1}get p(){return super.p+100}static st(){return super.st()+1}}
 let a=new A(1),b=new B;a.p=7;return [a.x,a.y,a.p,a.m(),A.s,A.st(),b.y,b.z,b.w,b.m(),b.p,B.st(),B.s,b instanceof A,a.has(b),a.has({}),A.name,B.length,Object.keys(b)]},[1,1,7,70,3,4,5,6,6,21,102,5,3,true,true,false,'A',0,['x','y','z','w']]);
t('class misc',()=>{let r=[];class A{static{r.push(this===A)}static n='q';['c'+1](){return 1}static async *g(){}'str'(){return 2}5(){return 3}}let C=class{};let D=class Z{who(){return Z.name}};let e=[];try{A()}catch(x){e=x.message}try{class X extends null{};new X}catch(x){r.push(x.name)}return [r,new A().c1(),new A().str(),new A()[5](),C.name,D.name,new D().who(),e,typeof A,A.prototype.constructor===A,Object.keys(A.prototype)]},[[true,'TypeError'],1,2,3,'C','Z','Z',"Class constructor A cannot be invoked without 'new'",'function',true,[]]);
t('class derived default',()=>{class A{constructor(...a){this.a=a}}class B extends A{}class C extends B{q=1}return [new B(1,2).a,new C(3).a,new C().q]},[[1,2],[3],1]);
t('class this before super',()=>{class A{}class B extends A{constructor(){this.x=1;super()}}new B},'!ReferenceError'); t('class no super',()=>{class A{}class B extends A{constructor(){}}new B},'!ReferenceError'); t('super arrow',()=>{class A{constructor(){this.v=1}f(){return 2}}class B extends A{constructor(){let s=()=>super();s();let g=()=>super.f()+this.v;this.r=g()}}return new B().r},3);
t('class arrow this in args',()=>{class A{constructor(f){this.f=f}}class B extends A{constructor(){super(()=>this.k);this.k=4}}return new B().f()},4);
t('extends builtin',()=>{class E extends Error{constructor(m){super(m);this.name='E'}}class L extends Array{sum(){return this.reduce((a,b)=>a+b,0)}}class M extends Map{g(k){return this.get(k)||0}}let e=new E('hi'),l=new L;l.push(1,2,3);let m=new M([[1,2]]);return [e instanceof E,e instanceof Error,String(e),l.length,l.sum(),Array.isArray(l),m.g(1),m.g(5),m.size]},[true,true,'E: hi',3,6,true,2,0,1]);
t('private err',()=>{class A{#x=1;static g(o){return o.#x}}return A.g({})},'!TypeError');
t('priv ops',()=>{class A{#x=1;f(){this.#x++;this.#x+=5;[this.#x]=[this.#x*2];return this.#x}get #q(){return 3}g(){return this.#q}}let a=new A;return [a.f(),a.g()]},[14,3]);
t('new.target',()=>{function F(){return new.target===F}let r;class A{constructor(){r=new.target.name}}class B extends A{}new B;return [F(),typeof new F,r]},[false,'object','B']);
t('gen',()=>{function*g(a){let x=yield a;let y=yield x+1;try{yield y}finally{yield 'fin'}return 9}let i=g(1);return [i.next('zz'),i.next(5),i.next(7),i.return(3),i.next(),i.next()]},[{value:1,done:false},{value:6,done:false},{value:7,done:false},{value:'fin',done:false},{value:3,done:true},{value:undefined,done:true}]);
t('gen*',()=>{function*a(){let r=yield*b();yield r;yield*[7,8];yield*'xy'}function*b(){yield 1;let q=yield 2;return q}let i=a();return [i.next().value,i.next().value,i.next('R').value,...i]},[1,2,'R',7,8,'x','y']);
t('gen throw',()=>{function*g(){try{yield 1}catch(e){yield 'c'+e}}let i=g();i.next();let r=[i.throw('E').value];try{i.throw(5)}catch(e){r.push(e)}return r.concat(i.next().done)},['cE',5,true]);
t('gen delegated return',()=>{let l=[];function*a(){try{yield*b()}finally{l.push('a')}}function*b(){try{yield 1;yield 2}finally{l.push('b')}}for(let x of a()){l.push(x);break}return l},[1,'b','a']);
t('gen locals',()=>{function*g(n){for(let i=0;i<n;i++){let f=()=>i*2;yield f}}return [...g(3)].map(f=>f())},[0,2,4]);
t('iter proto',()=>{let o={*[Symbol.iterator](){yield*[1,2,3]}};return [...o,Math.max(...o),Array.from(o).length]},[1,2,3,3,3]);
t('comma/void/in',()=>[(1,2),void 0,'a' in {a:1},1 in [1,2],delete [].x,'length' in []],[2,undefined,true,true,true,true]);
t('asi',()=>{let a=1
let b=2
let c=a
+b
let d=a;
++b
let f=function(){return
5}
return [a,b,c,f()]},[1,3,3,undefined]);
t('regex vs div',()=>{let a=10,g=2;let b=a/2/g;let r=/[/]\/x/.test('//x');return [b,r,a++/2]},[2.5,true,5]);
t('tag tpl',()=>{let f=(s,...v)=>[s.raw.join('|'),s.join('|'),v,Object.isFrozen(s)];let g=()=>f`a`;return [f`x\n${1}y${2}`,((x=>x)`q`)===((x=>x)`q`)]},[['x\\n|y|','x\n|y|',[1,2],true],false]);
t('toprim',()=>{let o={valueOf(){return 5},toString(){return 's'}};let d={[Symbol.toPrimitive](h){return h}};return [o+1,`${o}`,o*2,d+'',+d,`${d}`,[1,2]+'',{}+'',o>4]},[6,'s',10,'default',NaN,'string','1,2','[object Object]',true]);
t('bigint',()=>[2n**64n,-7n/2n,-7n%3n,5n>4,1n==1,typeof(5n*2n),BigInt(10)+1n,BigInt.asUintN(8,257n),(255n).toString(16),0n?1:2],[18446744073709551616n,-3n,-1n,true,true,'bigint',11n,1n,'ff',2]); t('bigint mix',()=>1n+1,'!TypeError');
t('fn props',()=>{function foo(a,b){}let bar=()=>{};let o={baz(){},get q(){return 1},qux:function(){}};return [foo.name,foo.length,bar.name,o.baz.name,o.qux.name,foo.bind(null,1).name,foo.bind(null,1).length,'prototype' in foo,'prototype' in bar,(function(){}).name,Object.getOwnPropertyDescriptor(o,'q').get.name]},['foo',2,'bar','baz','qux','bound foo',1,true,false,'','get q']);
t('fn expr name',()=>{let f=function g(n){return n?n*g(n-1):1};return f(5)},120); t('fn toString',()=>[(function  a ( x ) { return x }).toString(),(x=>x+1).toString(),class  Q { a(){} }.toString(),({f ( ) {}}).f.toString()],['function  a ( x ) { return x }','x=>x+1','class  Q { a(){} }','f ( ) {}']);
t('recursion',()=>{let f=n=>n?f(n-1)+1:0;let e;try{(function r(){r()})()}catch(x){e=x.name}return [f(2000),e]},[2000,'RangeError']);
t('eval',()=>[eval('1+2'),(0,eval)('var zq=5;zq*2'),new Function('a','b','return a*b')(3,4),eval('({a:1})').a],[3,10,12,1]);
t('syntax errors',()=>['let a;let a','a b','({a:1','for(','1=2','let x=','return 1','`${','class{','var 1a','if(1){','"abc','a?.b=1','new.target'].map(s=>{try{new Function(s);if(s=='return 1'||s=='new.target')return 1;eval('function qq(){'+s+'}');return 0}catch(e){return e.name=='SyntaxError'?1:e.name}}),Array(14).fill(1));
t('unicode id',()=>{let привет=1,$a_=2;var \u0061b=3;return [привет,$a_,ab]},[1,2,3]); t('getter on proto',()=>{let p={get x(){return this.y}};let o=Object.create(p);o.y=4;o.x=5;return [o.x,Object.keys(o)]},[4,['y']]); t('strict ro',()=>{'use strict';Object.freeze({a:1}).a=2},'!TypeError'); t('sloppy ro',()=>{let o=Object.freeze({a:1});o.a=2;return o.a},1);
t('for in',()=>{let p={a:1};let o=Object.create(p);o.b=2;o[1]=0;let r=[];for(let k in o)r.push(k);for(var i in 'ab')r.push(i);for(let k in null)r.push('no');return r},['1','b','a','0','1']); t('for in del',()=>{let o={a:1,b:2,c:3},r=[];for(let k in o){r.push(k);delete o.b}return r},['a','c']);
t('var in for closure',()=>{var o={};for(var x of [1,2])o[x]=()=>x;return [o[1](),x]},[2,2]); t('for of destr',()=>{let r=[];for(const [k,{v}] of Object.entries({a:{v:1},b:{v:2}}))r.push(k+v);return r},['a1','b2']);
t('for let no init',()=>{let r=[];for(let i=0,n=2;i<n;i++)r.push(i);let i=9;for(i of [1,2]);for(;;){break}return [r,i]},[[0,1],2]); t('comma for',()=>{let i,j;for(i=0,j=5;i<j;i++,j--);return [i,j]},[3,2]);
t('async arrow parse',()=>{let async=5;let f=async x=>x;let g=async(a,b)=>a;return [async,typeof f,f.constructor.name.length>0,g.length]},[5,'function',true,2]);
t('getter names',()=>{let get=1,set=2,of=3,let_=4,static_=5;return {get,set,of,async:1,await:2}},{get:1,set:2,of:3,async:1,await:2});
t('obj spread order',()=>JSON.stringify({b:1,a:2,...{c:3,b:4}}),'{"b":4,"a":2,"c":3}'); t('__proto__',()=>{let p={z:1};let o={__proto__:p};return [o.z,Object.keys(o),({'__proto__':null}) instanceof Object]},[1,[],false]);
t('logical chain',()=>{let f=x=>x&&x.a||'n';return [f(null),f({a:3}),f({})]},['n',3,'n']); t('cond nested',()=>[1,2,3].map(x=>x==1?'a':x==2?'b':'c'),['a','b','c']);
t('chain delete/call',()=>{let o={a:{b(){return this.c},c:7}};return [o?.a?.b(),o.z?.b.c.d(),o?.a['b']?.()]},[7,undefined,7]); t('super obj',()=>{let a={f(){return 'a'}};let b={__proto__:a,f(){return super.f()+'b'}};return b.f()},'ab');
t('super set',()=>{class A{set v(x){this._v=x*2}get v(){return this._v}}class B extends A{set v(x){super.v=x+1}get v(){return super.v}}let b=new B;b.v=1;b.v+=1;return b.v},12);
t('html comment',()=>eval('1 <!-- x\n+1'),2); t('exponent assoc',()=>[2**-1,(-2)**2],[0.5,4]); t('big switch in fn',()=>{let f=x=>{switch(typeof x){case'string':return 1;case'number':return 2}return 3};return [f(''),f(1),f({})]},[1,2,3]);
t('finally throw override',()=>{try{try{throw 1}finally{throw 2}}catch(e){return e}},2); t('catch no param',()=>{try{throw 1}catch{return 'ok'}},'ok'); t('nested fn args',()=>((a,b)=>(c=>a+b+c)(3))(1,2),6);
t('evalorder',()=>{let l=[];let f=x=>(l.push(x),x);f(1)+f(2)*f(3);let o={};o[f('a')]=f(4);[f(5),f(6)];return l},[1,2,3,'a',4,5,6]);
t('with',()=>new Function(`const o={a:1,f(){return this===o},n:{b:2}},r=[];let z=5;with(o){a=a+z;r.push(a,f(),typeof a,typeof nope,(()=>a)());with(n){b++;a++;r.push(b)}z=6;for(const i of [1,2]){if(i==2)break;r.push(i)}}r.push(o.a,o.n.b,z);with([1]){r.push(typeof values,length)}return r.join()`)(),'6,true,number,undefined,6,3,1,7,3,6,undefined,1');
t('with и Proxy',()=>{const p=new Proxy({},{has:(t,k)=>k==='x'||k==='g',get:(t,k)=>k==='x'?42:k==='g'?function(){return this===p}:undefined});return new Function('p','with(p){return [x,g(),typeof Math]}')(p).join()},'42,true,object');
t('RegExp.$1',()=>{/(\d+)-(\w)?/.exec('a12-');return RegExp.$1+'|'+RegExp.$2},'12|');
t('AsyncFunction',()=>{const A=Object.getPrototypeOf(async()=>{}).constructor,G=Object.getPrototypeOf(function*(){}).constructor;return [A.name,new A('a','return await a')(1) instanceof Promise,[...new G('yield 1;yield 2')()].join('-'),(async()=>{}) instanceof Function,typeof (async()=>{}).call,Object.prototype.toString.call(async()=>{})].join()},'AsyncFunction,true,1-2,true,function,[object AsyncFunction]');
t('CRLF в шаблоне',()=>[new Function('return `a\r\nb`')().length,new Function('return String.raw`a\r\nb`')().length].join(),'3,3');
print('00-lang: '+N+' проверок, провалов '+F); if(F)throw new Error('провалы');
