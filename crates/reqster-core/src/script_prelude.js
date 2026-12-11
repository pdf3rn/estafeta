// API `pm` para los scripts de petición y de pruebas.
// Recibe los datos en la global __INPUT y deja el resultado con __finish().
var __in = JSON.parse(__INPUT);
var __out = { tests: [], changes: [], logs: [], headerOps: [], url: null, method: null };

function __str(v) {
  if (typeof v === 'string') return v;
  if (v === undefined || v === null) return '';
  if (typeof v === 'object') { try { return JSON.stringify(v); } catch (e) { return String(v); } }
  return String(v);
}
function __fmt(v) {
  if (typeof v === 'string') return "'" + v + "'";
  if (v === undefined) return 'undefined';
  if (typeof v === 'function') return '[Function]';
  if (v instanceof RegExp) return String(v);
  try { var s = JSON.stringify(v); return s === undefined ? String(v) : (s.length > 60 ? s.slice(0, 60) + '…' : s); }
  catch (e) { return String(v); }
}
function __deepEq(a, b) {
  if (a === b) return true;
  if (typeof a === 'number' && typeof b === 'number') return a !== a && b !== b;
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  var ka = Object.keys(a), kb = Object.keys(b);
  if (ka.length !== kb.length) return false;
  for (var i = 0; i < ka.length; i++) {
    if (!Object.prototype.hasOwnProperty.call(b, ka[i]) || !__deepEq(a[ka[i]], b[ka[i]])) return false;
  }
  return true;
}
function __type(v) {
  if (v === null) return 'null';
  if (Array.isArray(v)) return 'array';
  if (v instanceof RegExp) return 'regexp';
  if (v instanceof Date) return 'date';
  return typeof v;
}

// ---------- consola ----------
function __log(level) {
  return function () {
    var parts = [];
    for (var i = 0; i < arguments.length; i++) {
      var a = arguments[i];
      parts.push(typeof a === 'string' ? a : __fmt(a));
    }
    __out.logs.push({ level: level, text: parts.join(' ') });
  };
}
var console = { log: __log('log'), info: __log('info'), warn: __log('warn'), error: __log('error'), debug: __log('log') };

// ---------- variables ----------
function VarStore(scope, values, enabled) {
  this._scope = scope;
  this._v = {};
  this._enabled = enabled;
  var self = this;
  (values || []).forEach(function (p) { self._v[p[0]] = p[1]; });
}
VarStore.prototype.get = function (k) { return Object.prototype.hasOwnProperty.call(this._v, k) ? this._v[k] : undefined; };
VarStore.prototype.has = function (k) { return Object.prototype.hasOwnProperty.call(this._v, k); };
VarStore.prototype.set = function (k, v) {
  k = String(k);
  var s = __str(v);
  this._v[k] = s;
  __out.changes.push({ scope: this._scope, key: k, value: s });
};
VarStore.prototype.unset = function (k) {
  k = String(k);
  delete this._v[k];
  __out.changes.push({ scope: this._scope, key: k, value: null });
};
VarStore.prototype.clear = function () {
  var self = this;
  Object.keys(this._v).forEach(function (k) { self.unset(k); });
};
VarStore.prototype.toObject = function () { return Object.assign({}, this._v); };
VarStore.prototype.replaceIn = function (s) { return pm.variables.replaceIn(s); };

var __globals = new VarStore('globals', __in.globals, true);
var __collection = new VarStore('collection', __in.collection, true);
var __environment = new VarStore('environment', __in.environment, __in.hasEnvironment);
var __locals = new VarStore('local', __in.locals, true);
var __data = new VarStore('data', __in.data, true);
__data.set = __data.unset = __data.clear = function () { throw new Error('pm.iterationData es de solo lectura'); };

var __variables = {
  get: function (k) {
    var stores = [__locals, __data, __environment, __collection, __globals];
    for (var i = 0; i < stores.length; i++) if (stores[i].has(k)) return stores[i].get(k);
    return undefined;
  },
  has: function (k) { return this.get(k) !== undefined; },
  set: function (k, v) { __locals.set(k, v); },
  unset: function (k) { __locals.unset(k); },
  toObject: function () {
    return Object.assign({}, __globals.toObject(), __collection.toObject(), __environment.toObject(), __data.toObject(), __locals.toObject());
  },
  replaceIn: function (s) {
    var self = this;
    return String(s).replace(/\{\{\s*([^{}]+?)\s*\}\}/g, function (m, name) {
      var v = self.get(name);
      return v === undefined ? m : v;
    });
  }
};

// ---------- encabezados ----------
function HeaderList(pairs, mutable) {
  this._h = (pairs || []).map(function (p) { return { key: p[0], value: p[1] }; });
  this._mutable = mutable;
}
HeaderList.prototype._find = function (name) {
  var n = String(name).toLowerCase();
  for (var i = 0; i < this._h.length; i++) if (this._h[i].key.toLowerCase() === n) return this._h[i];
  return undefined;
};
HeaderList.prototype.get = function (name) { var h = this._find(name); return h ? h.value : undefined; };
HeaderList.prototype.has = function (name, value) {
  var h = this._find(name);
  if (!h) return false;
  return value === undefined ? true : h.value === String(value);
};
HeaderList.prototype.toObject = function () {
  var o = {};
  this._h.forEach(function (h) { o[h.key] = h.value; });
  return o;
};
HeaderList.prototype.all = function () { return this._h.map(function (h) { return { key: h.key, value: h.value }; }); };
HeaderList.prototype.each = function (fn) { this._h.forEach(function (h) { fn({ key: h.key, value: h.value }); }); };
HeaderList.prototype.count = function () { return this._h.length; };
HeaderList.prototype._norm = function (h, v) {
  if (typeof h === 'string') {
    if (v !== undefined) return { key: h, value: __str(v) };
    var ix = h.indexOf(':');
    return ix < 0 ? { key: h.trim(), value: '' } : { key: h.slice(0, ix).trim(), value: h.slice(ix + 1).trim() };
  }
  return { key: String(h.key), value: __str(h.value) };
};
HeaderList.prototype.add = function (h, v) {
  if (!this._mutable) throw new Error('Los encabezados de la respuesta no se pueden cambiar');
  var n = this._norm(h, v);
  this._h.push(n);
  __out.headerOps.push({ op: 'add', key: n.key, value: n.value });
};
HeaderList.prototype.upsert = function (h, v) {
  if (!this._mutable) throw new Error('Los encabezados de la respuesta no se pueden cambiar');
  var n = this._norm(h, v);
  var cur = this._find(n.key);
  if (cur) cur.value = n.value; else this._h.push(n);
  __out.headerOps.push({ op: 'upsert', key: n.key, value: n.value });
};
HeaderList.prototype.remove = function (name) {
  if (!this._mutable) throw new Error('Los encabezados de la respuesta no se pueden cambiar');
  var key = typeof name === 'string' ? name : name.key;
  var n = String(key).toLowerCase();
  this._h = this._h.filter(function (h) { return h.key.toLowerCase() !== n; });
  __out.headerOps.push({ op: 'remove', key: String(key), value: '' });
};

// ---------- aserciones (estilo chai) ----------
function AssertionError(message) {
  this.name = 'AssertionError';
  this.message = message;
}
AssertionError.prototype = Object.create(Error.prototype);
AssertionError.prototype.constructor = AssertionError;

function Assertion(obj, msg) {
  this._obj = obj;
  this._neg = false;
  this._deep = false;
  this._msg = msg;
}
['to', 'be', 'been', 'is', 'that', 'which', 'and', 'has', 'have', 'with', 'at', 'of', 'same', 'but', 'does', 'still', 'also', 'own', 'any', 'all', 'nested']
  .forEach(function (w) { Object.defineProperty(Assertion.prototype, w, { get: function () { return this; } }); });
Object.defineProperty(Assertion.prototype, 'not', { get: function () { this._neg = !this._neg; return this; } });
Object.defineProperty(Assertion.prototype, 'deep', { get: function () { this._deep = true; return this; } });

Assertion.prototype._assert = function (cond, msg, negMsg) {
  var ok = this._neg ? !cond : !!cond;
  if (!ok) throw new AssertionError((this._msg ? this._msg + ': ' : '') + (this._neg ? negMsg : msg));
  return this;
};
Assertion.prototype._isResp = function () { return this._obj && this._obj.__isResponse === true; };

function __getter(name, fn) { Object.defineProperty(Assertion.prototype, name, { get: fn }); }
__getter('ok', function () {
  if (this._isResp()) {
    var c = this._obj.code;
    return this._assert(c >= 200 && c < 300, 'se esperaba un estado 2xx y llegó ' + c, 'no se esperaba un estado 2xx y llegó ' + c);
  }
  return this._assert(this._obj, 'se esperaba que ' + __fmt(this._obj) + ' fuera verdadero', 'se esperaba que ' + __fmt(this._obj) + ' fuera falso');
});
__getter('success', function () { return this.ok; });
__getter('true', function () { return this._assert(this._obj === true, 'se esperaba true y llegó ' + __fmt(this._obj), 'no se esperaba true'); });
__getter('false', function () { return this._assert(this._obj === false, 'se esperaba false y llegó ' + __fmt(this._obj), 'no se esperaba false'); });
__getter('null', function () { return this._assert(this._obj === null, 'se esperaba null y llegó ' + __fmt(this._obj), 'no se esperaba null'); });
__getter('undefined', function () { return this._assert(this._obj === undefined, 'se esperaba undefined y llegó ' + __fmt(this._obj), 'no se esperaba undefined'); });
__getter('NaN', function () { return this._assert(this._obj !== this._obj, 'se esperaba NaN', 'no se esperaba NaN'); });
__getter('exist', function () { return this._assert(this._obj !== null && this._obj !== undefined, 'se esperaba que existiera un valor', 'se esperaba que no existiera y llegó ' + __fmt(this._obj)); });
__getter('empty', function () {
  var o = this._obj, e;
  if (typeof o === 'string' || Array.isArray(o)) e = o.length === 0;
  else if (o && typeof o === 'object') e = Object.keys(o).length === 0;
  else e = !o;
  return this._assert(e, 'se esperaba que ' + __fmt(o) + ' estuviera vacío', 'se esperaba que ' + __fmt(o) + ' no estuviera vacío');
});
__getter('json', function () {
  var ok = true;
  try { this._obj.json(); } catch (e) { ok = false; }
  return this._assert(ok, 'se esperaba un cuerpo JSON válido', 'no se esperaba un cuerpo JSON');
});
__getter('withBody', function () {
  var t = this._isResp() ? this._obj.text() : this._obj;
  return this._assert(t && t.length > 0, 'se esperaba un cuerpo', 'se esperaba un cuerpo vacío');
});
function __range(name, lo, hi) {
  __getter(name, function () {
    var c = this._obj.code;
    return this._assert(c >= lo && c <= hi, 'se esperaba un estado ' + name + ' y llegó ' + c, 'no se esperaba un estado ' + name + ' y llegó ' + c);
  });
}
__range('info', 100, 199);
__range('redirection', 300, 399);
__range('clientError', 400, 499);
__range('serverError', 500, 599);
__range('error', 400, 599);

Assertion.prototype.a = Assertion.prototype.an = function (t) {
  var got = __type(this._obj);
  t = String(t).toLowerCase();
  return this._assert(got === t, 'se esperaba que ' + __fmt(this._obj) + ' fuera de tipo ' + t + ' y es ' + got, 'se esperaba que ' + __fmt(this._obj) + ' no fuera de tipo ' + t);
};
Assertion.prototype.equal = Assertion.prototype.equals = Assertion.prototype.eq = function (v) {
  var ok = this._deep ? __deepEq(this._obj, v) : this._obj === v;
  return this._assert(ok, 'se esperaba ' + __fmt(v) + ' y llegó ' + __fmt(this._obj), 'se esperaba algo distinto de ' + __fmt(v));
};
Assertion.prototype.eql = function (v) {
  return this._assert(__deepEq(this._obj, v), 'se esperaba ' + __fmt(v) + ' y llegó ' + __fmt(this._obj), 'se esperaba algo distinto de ' + __fmt(v));
};
Assertion.prototype.above = Assertion.prototype.gt = Assertion.prototype.greaterThan = function (n) {
  return this._assert(this._obj > n, 'se esperaba que ' + __fmt(this._obj) + ' fuera mayor que ' + n, 'se esperaba que ' + __fmt(this._obj) + ' no fuera mayor que ' + n);
};
Assertion.prototype.below = Assertion.prototype.lt = Assertion.prototype.lessThan = function (n) {
  return this._assert(this._obj < n, 'se esperaba que ' + __fmt(this._obj) + ' fuera menor que ' + n, 'se esperaba que ' + __fmt(this._obj) + ' no fuera menor que ' + n);
};
Assertion.prototype.least = Assertion.prototype.gte = function (n) {
  return this._assert(this._obj >= n, 'se esperaba que ' + __fmt(this._obj) + ' fuera al menos ' + n, 'se esperaba que ' + __fmt(this._obj) + ' fuera menor que ' + n);
};
Assertion.prototype.most = Assertion.prototype.lte = function (n) {
  return this._assert(this._obj <= n, 'se esperaba que ' + __fmt(this._obj) + ' fuera como mucho ' + n, 'se esperaba que ' + __fmt(this._obj) + ' fuera mayor que ' + n);
};
Assertion.prototype.within = function (a, b) {
  return this._assert(this._obj >= a && this._obj <= b, 'se esperaba que ' + __fmt(this._obj) + ' estuviera entre ' + a + ' y ' + b, 'se esperaba que ' + __fmt(this._obj) + ' no estuviera entre ' + a + ' y ' + b);
};
Assertion.prototype.include = Assertion.prototype.includes = Assertion.prototype.contain = Assertion.prototype.contains = function (v) {
  var o = this._obj, ok;
  if (typeof o === 'string') ok = o.indexOf(v) >= 0;
  else if (Array.isArray(o)) {
    var deep = this._deep || (v !== null && typeof v === 'object');
    ok = o.some(function (x) { return deep ? __deepEq(x, v) : x === v; });
  } else if (o && typeof o === 'object' && v && typeof v === 'object') {
    ok = Object.keys(v).every(function (k) { return __deepEq(o[k], v[k]); });
  } else ok = false;
  return this._assert(ok, 'se esperaba que ' + __fmt(o) + ' incluyera ' + __fmt(v), 'se esperaba que ' + __fmt(o) + ' no incluyera ' + __fmt(v));
};
Assertion.prototype.property = function (name, val) {
  var o = this._obj;
  var has = o !== null && o !== undefined && (typeof o === 'object' || typeof o === 'function') ? name in o : (o !== null && o !== undefined && o[name] !== undefined);
  if (val === undefined || !has) {
    this._assert(has, 'se esperaba que ' + __fmt(o) + ' tuviera la propiedad ' + __fmt(name), 'se esperaba que ' + __fmt(o) + ' no tuviera la propiedad ' + __fmt(name));
  }
  if (val !== undefined && has) {
    var ok = this._deep ? __deepEq(o[name], val) : o[name] === val;
    this._assert(ok, 'se esperaba que la propiedad ' + __fmt(name) + ' valiera ' + __fmt(val) + ' y vale ' + __fmt(o[name]), 'se esperaba que la propiedad ' + __fmt(name) + ' no valiera ' + __fmt(val));
  }
  if (!this._neg && has) this._obj = o[name];
  return this;
};
Assertion.prototype.lengthOf = Assertion.prototype.length = function (n) {
  var o = this._obj;
  var len = o === null || o === undefined ? undefined : (o.length !== undefined ? o.length : (typeof o === 'object' ? Object.keys(o).length : undefined));
  return this._assert(len === n, 'se esperaba largo ' + n + ' y es ' + len, 'se esperaba un largo distinto de ' + n);
};
Assertion.prototype.match = Assertion.prototype.matches = function (re) {
  return this._assert(re.test(String(this._obj)), 'se esperaba que ' + __fmt(this._obj) + ' coincidiera con ' + re, 'se esperaba que ' + __fmt(this._obj) + ' no coincidiera con ' + re);
};
Assertion.prototype.string = function (s) {
  return this._assert(String(this._obj).indexOf(s) >= 0, 'se esperaba que ' + __fmt(this._obj) + ' contuviera ' + __fmt(s), 'se esperaba que ' + __fmt(this._obj) + ' no contuviera ' + __fmt(s));
};
Assertion.prototype.oneOf = function (list) {
  var o = this._obj;
  var ok = list.some(function (x) { return __deepEq(x, o); });
  return this._assert(ok, 'se esperaba que ' + __fmt(o) + ' fuera uno de ' + __fmt(list), 'se esperaba que ' + __fmt(o) + ' no fuera uno de ' + __fmt(list));
};
Assertion.prototype.keys = Assertion.prototype.key = function () {
  var ks = Array.isArray(arguments[0]) ? arguments[0] : Array.prototype.slice.call(arguments);
  var o = this._obj || {};
  var ok = ks.every(function (k) { return Object.prototype.hasOwnProperty.call(o, k); });
  return this._assert(ok, 'se esperaba que ' + __fmt(o) + ' tuviera las claves ' + __fmt(ks), 'se esperaba que ' + __fmt(o) + ' no tuviera las claves ' + __fmt(ks));
};
Assertion.prototype.members = function (list) {
  var o = this._obj || [];
  var ok = o.length === list.length && list.every(function (x) { return o.some(function (y) { return __deepEq(x, y); }); });
  return this._assert(ok, 'se esperaba que ' + __fmt(o) + ' tuviera los elementos ' + __fmt(list), 'se esperaba que ' + __fmt(o) + ' no tuviera los elementos ' + __fmt(list));
};
Assertion.prototype.satisfy = Assertion.prototype.satisfies = function (fn) {
  return this._assert(fn(this._obj), 'se esperaba que ' + __fmt(this._obj) + ' cumpliera la condición', 'se esperaba que ' + __fmt(this._obj) + ' no cumpliera la condición');
};
Assertion.prototype.instanceOf = Assertion.prototype.instanceof = function (C) {
  return this._assert(this._obj instanceof C, 'se esperaba una instancia de ' + (C && C.name), 'no se esperaba una instancia de ' + (C && C.name));
};
Assertion.prototype.status = function (c) {
  var r = this._obj;
  if (typeof c === 'string') {
    return this._assert(r.status === c, 'se esperaba el estado ' + __fmt(c) + ' y llegó ' + __fmt(r.status), 'no se esperaba el estado ' + __fmt(c));
  }
  return this._assert(r.code === c, 'se esperaba el estado ' + c + ' y llegó ' + r.code, 'no se esperaba el estado ' + c);
};
Assertion.prototype.header = function (name, value) {
  var h = this._obj.headers;
  if (value === undefined) {
    return this._assert(h.has(name), 'se esperaba el encabezado ' + __fmt(name), 'no se esperaba el encabezado ' + __fmt(name));
  }
  var got = h.get(name);
  return this._assert(got === String(value), 'se esperaba que ' + name + ' fuera ' + __fmt(String(value)) + ' y es ' + __fmt(got), 'se esperaba que ' + name + ' no fuera ' + __fmt(String(value)));
};
Assertion.prototype.body = function (b) {
  var t = this._obj.text();
  if (b === undefined) return this._assert(t.length > 0, 'se esperaba un cuerpo', 'se esperaba un cuerpo vacío');
  if (b instanceof RegExp) return this._assert(b.test(t), 'se esperaba que el cuerpo coincidiera con ' + b, 'se esperaba que el cuerpo no coincidiera con ' + b);
  if (typeof b === 'object') {
    var j; try { j = this._obj.json(); } catch (e) { j = undefined; }
    return this._assert(__deepEq(j, b), 'el cuerpo JSON no es el esperado', 'el cuerpo JSON no debía ser ese');
  }
  return this._assert(t === String(b), 'se esperaba el cuerpo ' + __fmt(String(b)), 'no se esperaba ese cuerpo');
};
Assertion.prototype.jsonBody = function (path, value) {
  var j = this._obj.json();
  if (path === undefined) return this._assert(j !== undefined, 'se esperaba un cuerpo JSON', 'no se esperaba un cuerpo JSON');
  var cur = j, found = true;
  String(path).replace(/\[(\d+)\]/g, '.$1').split('.').forEach(function (k) {
    if (!found || k === '') return;
    if (cur !== null && typeof cur === 'object' && k in cur) cur = cur[k]; else found = false;
  });
  if (value === undefined) return this._assert(found, 'se esperaba que el JSON tuviera ' + path, 'se esperaba que el JSON no tuviera ' + path);
  return this._assert(found && __deepEq(cur, value), 'se esperaba que ' + path + ' valiera ' + __fmt(value) + ' y vale ' + __fmt(found ? cur : undefined), 'se esperaba que ' + path + ' no valiera ' + __fmt(value));
};
Assertion.prototype.responseTime = function () { return new Assertion(this._obj.responseTime, this._msg); };

function __expect(v, msg) { return new Assertion(v, msg); }
__expect.fail = function (msg) { throw new AssertionError(msg || 'falló'); };

// ---------- petición y respuesta ----------
var __req = __in.request;
function Url(raw) { this._raw = raw; }
Url.prototype.toString = function () { return this._raw; };
Url.prototype.update = function (s) { this._raw = String(s); __out.url = this._raw; };
Url.prototype.getHost = function () { var m = /^[a-z]+:\/\/([^\/?#:]+)/i.exec(this._raw); return m ? m[1] : ''; };
Url.prototype.getPath = function () { var m = /^[a-z]+:\/\/[^\/?#]+([^?#]*)/i.exec(this._raw); return m && m[1] ? m[1] : '/'; };

var __request = {
  _url: new Url(__req.url),
  _method: __req.method,
  name: __req.name,
  headers: new HeaderList(__req.headers, __in.phase === 'pre'),
  body: __req.body
};
Object.defineProperty(__request, 'url', {
  get: function () { return this._url; },
  set: function (v) { this._url = new Url(String(v)); __out.url = String(v); }
});
Object.defineProperty(__request, 'method', {
  get: function () { return this._method; },
  set: function (v) { this._method = String(v).toUpperCase(); __out.method = this._method; }
});
__request.addHeader = function (h) { this.headers.add(h); };
__request.removeHeader = function (n) { this.headers.remove(n); };

function __makeResponse(__r) {
  var __jsonCache;
  var res = {
    __isResponse: true,
    code: __r.code,
    status: __r.status,
    responseTime: __r.time,
    responseSize: __r.size,
    headers: new HeaderList(__r.headers, false),
    cookies: { get: function (n) { var c = __r.cookies.filter(function (x) { return x[0] === n; })[0]; return c ? c[1] : undefined; },
               has: function (n) { return __r.cookies.some(function (x) { return x[0] === n; }); },
               toObject: function () { var o = {}; __r.cookies.forEach(function (c) { o[c[0]] = c[1]; }); return o; } },
    text: function () { return __r.body; },
    json: function () {
      if (__jsonCache === undefined) {
        try { __jsonCache = JSON.parse(__r.body); }
        catch (e) { throw new Error('JSONError: la respuesta no es JSON válido (' + e.message + ')'); }
      }
      return __jsonCache;
    }
  };
  Object.defineProperty(res, 'to', { get: function () { return new Assertion(res); } });
  return res;
}
var __response = __in.response ? __makeResponse(__in.response) : null;

// pm.sendRequest(url | {url, method, header, body}, callback?)
// Sin callback devuelve una promesa. Las {{variables}} se reemplazan.
function __sendRequest(req, cb) {
  var spec = typeof req === 'string' ? { url: req } : (req || {});
  var rep = function (v) { return pm.variables.replaceIn(String(v)); };
  var url = spec.url;
  if (url && typeof url === 'object' && !(url instanceof Url)) url = url.raw !== undefined ? url.raw : String(url);
  var out = { url: rep(url === undefined ? '' : url), method: String(spec.method || 'GET').toUpperCase(), headers: [], mode: '', raw: '', urlencoded: [] };
  var h = spec.header !== undefined ? spec.header : spec.headers;
  if (h instanceof HeaderList) h = h.toObject();
  if (Array.isArray(h)) {
    h.forEach(function (x) {
      if (typeof x === 'string') { var i = x.indexOf(':'); if (i > 0) out.headers.push([x.slice(0, i).trim(), rep(x.slice(i + 1).trim())]); }
      else if (x && !x.disabled && x.key !== undefined) out.headers.push([String(x.key), rep(x.value === undefined ? '' : x.value)]);
    });
  } else if (typeof h === 'string') {
    h.split(/\r?\n/).forEach(function (l) { var i = l.indexOf(':'); if (i > 0) out.headers.push([l.slice(0, i).trim(), rep(l.slice(i + 1).trim())]); });
  } else if (h && typeof h === 'object') {
    Object.keys(h).forEach(function (k) { out.headers.push([k, rep(h[k])]); });
  }
  var b = spec.body;
  if (b !== undefined && b !== null) {
    if (typeof b === 'string') { out.mode = 'raw'; out.raw = rep(b); }
    else if (b.mode === 'urlencoded' || (b.urlencoded && !b.mode)) {
      out.mode = 'urlencoded';
      var u = b.urlencoded || [];
      if (Array.isArray(u)) u.forEach(function (x) { if (x && !x.disabled) out.urlencoded.push([String(x.key), rep(x.value === undefined ? '' : x.value)]); });
      else Object.keys(u).forEach(function (k) { out.urlencoded.push([k, rep(u[k])]); });
    } else if (b.mode === 'raw' || b.raw !== undefined) {
      out.mode = 'raw';
      out.raw = typeof b.raw === 'string' ? rep(b.raw) : JSON.stringify(b.raw);
      var lang = b.options && b.options.raw && b.options.raw.language;
      var hasCt = out.headers.some(function (x) { return x[0].toLowerCase() === 'content-type'; });
      if (!hasCt && (lang === 'json' || typeof b.raw === 'object')) out.headers.push(['Content-Type', 'application/json']);
    } else if (typeof b === 'object') {
      out.mode = 'raw'; out.raw = JSON.stringify(b);
      if (!out.headers.some(function (x) { return x[0].toLowerCase() === 'content-type'; })) out.headers.push(['Content-Type', 'application/json']);
    }
  }
  var r = JSON.parse(__sendNative(JSON.stringify(out)));
  var err = r.err !== undefined ? new Error(r.err) : null;
  var res = r.ok ? __makeResponse(r.ok) : null;
  if (typeof cb === 'function') { cb(err, res); return undefined; }
  return err ? Promise.reject(err) : Promise.resolve(res);
}

// ---------- pm ----------
var pm = {
  environment: __environment,
  collectionVariables: __collection,
  globals: __globals,
  variables: __variables,
  iterationData: __data,
  request: __request,
  response: __response,
  info: { requestName: __req.name, iteration: __in.iteration, eventName: __in.phase === 'pre' ? 'prerequest' : 'test' },
  expect: __expect,
  test: function (name, fn) {
    var t = { name: String(name), passed: true, error: null, skipped: false };
    try {
      if (typeof fn === 'function') fn();
    } catch (e) {
      t.passed = false;
      t.error = e && e.message !== undefined ? String(e.message) : String(e);
    }
    __out.tests.push(t);
  },
  sendRequest: __sendRequest,
  execution: { skipRequest: function () { __out.skip = true; } }
};
pm.test.skip = function (name) { __out.tests.push({ name: String(name), passed: true, error: null, skipped: true }); };
pm.environment.name = __in.environmentName;

// ---------- API antigua (tests[...], responseBody, ...) ----------
var tests = {};
var environment = __environment.toObject();
var globals = __globals.toObject();
var request = { url: __req.url, method: __req.method, headers: __request.headers.toObject(), name: __req.name };
if (__response) {
  var responseBody = __response.text();
  var responseCode = { code: __response.code, name: __response.status };
  var responseTime = __response.responseTime;
  var responseHeaders = __response.headers.toObject();
}

function __finish() {
  Object.keys(tests).forEach(function (k) {
    __out.tests.push({ name: k, passed: !!tests[k], error: tests[k] ? null : 'dio falso', skipped: false });
  });
  return JSON.stringify(__out);
}
