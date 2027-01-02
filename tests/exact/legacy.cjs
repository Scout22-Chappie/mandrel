// Historical stream reader. One common denominator represents every finite
// old component exactly, including the smallest subnormal.
const assert = require("node:assert/strict");
const scale = 1n << 192n;
const abs = n => n < 0n ? -n : n;
function word(bytes, offset) {
    const v = bytes.readUInt32LE(offset);
    const e = (v >>> 23) & 255;
    assert.notEqual(e, 255);
    const m = BigInt((v & 0x7fffff) | (e ? 0x800000 : 0));
    const n = m << BigInt((e || 1) + 42);
    return v >>> 31 ? -n : n;
}
function div(n,d) {
    assert.ok(d > 0n);
    return (n < 0n ? -1n : 1n) * ((abs(n) + d/2n) / d);
}
function decimal(token) {
    const [base,exp="0"] = token.split(/[eE]/);
    const [whole,digits=""] = base.split(".");
    const n = BigInt(whole+digits) * scale;
    const power = BigInt(exp)-BigInt(digits.length);
    return power >= 0n ? n * 10n**power : div(n, 10n**(-power));
}
// Tokenize before converting a number. JSON.parse revivers receive an
// already rounded numeric value, even if they later read the source text.
class Rational {
    constructor(numerator, denominator) {
        this.numerator = numerator;
        this.denominator = denominator;
    }
}
function structural(token) {
    const [base, exp="0"] = token.split(/[eE]/);
    const [whole, digits=""] = base.split(".");
    const power = BigInt(exp) - BigInt(digits.length);
    assert.ok(abs(power) <= 10000n, "numeric exponent too large");
    let n = BigInt(whole+digits);
    if (power > 0n) n *= 10n**power;
    let d = power < 0n ? 10n**(-power) : 1n;
    for (let a=abs(n), b=d; ; [a,b]=[b,a%b]) {
        if (b===0n) { n/=a; d/=a; break; }
    }
    if (d!==1n) return new Rational(n,d);
    // Array offsets, lengths and enum codes use the host index type.
    return abs(n)<=9007199254740991n ? Number(n) : n;
}
function positive(v) {
    return v instanceof Rational ? v.numerator>0n : v>0;
}
function parseDocument(bytes, number=structural) {
    const src = bytes.toString();
    let at = 0;
    const ws = () => {while(at<src.length && /[ \t\r\n]/.test(src[at]))at++;};
    const take = c => {ws();if(src[at]!==c)return false;at++;return true;};
    const quoted=/"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
    const scalar=/-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/y;
    function scan(re) {
        ws();re.lastIndex=at;
        const m=re.exec(src);
        assert.ok(m,"invalid JSON at "+at);
        at=re.lastIndex;return m[0];
    }
    function value() {
        if (take("{")) {
            const obj=Object.create(null);
            if(take("}"))return obj;
            do {
                const key=JSON.parse(scan(quoted));
                assert.ok(!Object.hasOwn(obj,key) && take(":"),"duplicate or invalid key "+key);
                obj[key]=value();
            }while(take(","));
            assert.ok(take("}"));return obj;
        }
        if(take("[")){
            const array=[];
            if(take("]"))return array;
            do { array.push(value()); }while(take(","));
            assert.ok(take("]"));return array;
        }
        if(src[at]==='"')return JSON.parse(scan(quoted));
        for(const label of ["null","true","false"]){
            if(src.startsWith(label,at)){at+=label.length;return JSON.parse(label);}
        }
        return number(scan(scalar));
    }
    const result=value();ws();assert.equal(at,src.length);
    return result;
}
function exactDocument(bytes) {
    return parseDocument(bytes, decimal);
}
function root(n) {
    assert.ok(n >= 0n);
    if (!n) return 0n;
    let x = 1n << ((BigInt(n.toString(2).length)+1n)/2n);
    for (;;) {
        const y = (x+n/x)/2n;
        if (y>=x) return x + BigInt(n-x*x>x);
        x=y;
    }
}
function atanInverse(d) {
    let n=scale, sum=0n;
    for(let k=1n;n!==0n;k+=2n){
        const term=div(n,d);
        sum+=div(term,k);
        n=-div(term,d);
    }
    return sum;
}
const pi=16n*atanInverse(5n)-4n*atanInverse(239n);
function sin(angle) {
    const period=pi*2n;
    const x=((angle+pi)%period+period)%period-pi;
    let term=x, sum=x;
    for(let k=2n;term!==0n;k+=2n){
        term=-div(term*x*x,scale*scale*k*(k+1n));
        sum+=term;
    }
    return sum;
}
module.exports={word,scale,abs,div,root,pi,sin,exactDocument,parseDocument,positive};
