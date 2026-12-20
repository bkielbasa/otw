//! User functions inlined where they are called, and statements: blocks, flow, locals and initialiser lists.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Gen {
    // ── Functions ─────────────────────────────────────────────────────

    /// Generate a function's body in place, with its parameters bound to
    /// `args` (places for out parameters); its value.
    pub fn inline(&mut self, f: &Rc<Function>, args: Vec<Val>) -> R<Val> {
        self.depth += 1;
        if self.depth > 64 {
            return err(format!("'{}' calls itself", f.name));
        }
        let ret_ty = self.resolve(&f.ret)?;
        let ret = if ret_ty == Ty::Void { None } else { Some(self.tmp(&ret_ty)) };
        let body = f.body.clone().unwrap_or_default();
        let early = has_early_return(&body);
        let returned = if early { Some(self.tmp(&BOOL)) } else { None };
        if let Some(flag) = &returned {
            self.store(flag, &Val::uint(0))?;
        }
        let mut scope = HashMap::new();
        for (p, a) in f.params.iter().zip(args) {
            scope.insert(p.name.clone(), Var { val: a });
        }
        let saved_scopes = core::mem::take(&mut self.scopes);
        // Globals stay visible; the caller's locals do not.
        self.scopes.push(scope);
        self.frames.push(Frame { ret: ret.clone(), returned: returned.clone(), flow_depth: self.flow.len() });
        if early {
            self.emit(op::LOOP, &[]);
            self.flow.push(Flow::Loop { step: None, cond_at_end: None });
        }
        let mark = self.next_temp;
        self.inlining.push(f.clone());
        let result = self.statements(&body);
        self.inlining.pop();
        self.next_temp = mark;
        if early {
            self.emit(op::BREAK, &[]);
            self.emit(op::ENDLOOP, &[]);
            self.flow.pop();
        }
        self.frames.pop();
        self.scopes = saved_scopes;
        self.depth -= 1;
        result?;
        Ok(ret.unwrap_or_else(Val::void))
    }

    /// Call a user function: the overload that fits the arguments best.
    pub fn call_user(&mut self, name: &str, args: &[Expr]) -> R<Option<Val>> {
        let candidates: Vec<Rc<Function>> =
            self.functions.iter().filter(|f| f.name == name && f.params.len() == args.len() && f.body.is_some()).cloned().collect();
        if candidates.is_empty() {
            return Ok(None);
        }
        let mut values = Vec::new();
        for a in args {
            values.push(self.expr(a)?);
        }
        let mut best: Option<(u32, Rc<Function>)> = None;
        for f in &candidates {
            let mut cost = 0;
            let mut ok = true;
            for (p, v) in f.params.iter().zip(&values) {
                let base = self.resolve(&p.ty)?;
                let ty = self.with_arrays(base, &p.arrays)?;
                match conversion_cost(&v.ty, &ty) {
                    Some(c) => cost += c,
                    None => ok = false,
                }
            }
            if ok && best.as_ref().is_none_or(|(c, _)| cost < *c) {
                best = Some((cost, f.clone()));
            }
        }
        let Some((_, f)) = best else {
            let types: Vec<String> = values.iter().map(|v| v.ty.name()).collect();
            return err(format!("'{name}': no matching overload for ({})", types.join(", ")));
        };
        let mut bound = Vec::new();
        let mut writebacks = Vec::new();
        for (p, v) in f.params.iter().zip(&values) {
            let base = self.resolve(&p.ty)?;
            let ty = self.with_arrays(base, &p.arrays)?;
            if p.modifiers.is_out {
                let t = self.tmp(&ty);
                if p.modifiers.is_in {
                    let c = self.coerce(v, &ty)?;
                    self.store(&t, &c)?;
                }
                writebacks.push((v.clone(), t.clone()));
                bound.push(t);
                continue;
            }
            let c = self.coerce(v, &ty)?;
            // Constants, objects and uniforms are bound as they are (a
            // sampler index stays a constant); the rest is copied, as
            // the function may change its parameter.
            let keep = matches!(c.at, At::Imm(_) | At::Object(_) | At::ObjectSelect(..))
                || (!assigns(&f.body.clone().unwrap_or_default(), &p.name) && is_readonly(&c));
            bound.push(if keep { c } else { self.copy(&c)? });
        }
        let result = self.inline(&f, bound)?;
        for (to, from) in writebacks {
            let c = self.coerce(&from, &to.ty)?;
            self.store(&to, &c)?;
        }
        Ok(Some(result))
    }

    // ── Statements ────────────────────────────────────────────────────

    fn block(&mut self, stmts: &[Stmt]) -> R<()> {
        self.scopes.push(HashMap::new());
        let mark = self.next_temp;
        let result = self.statements(stmts);
        self.next_temp = mark;
        self.scopes.pop();
        result
    }

    /// Statements in turn. The temporaries a statement's expressions take
    /// are free again after it (declarations keep theirs: variables live
    /// on); the most ever taken is what the program declares.
    fn statements(&mut self, stmts: &[Stmt]) -> R<()> {
        for s in stmts {
            let mark = self.next_temp;
            self.stmt(s)?;
            if !matches!(s, Stmt::Decl(_)) {
                self.next_temp = mark;
            }
        }
        Ok(())
    }

    pub fn stmt(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Empty => Ok(()),
            Stmt::Expr(e) => {
                self.expr(e)?;
                Ok(())
            }
            Stmt::Decl(decls) => {
                for d in decls {
                    self.local(d)?;
                }
                Ok(())
            }
            Stmt::Block(b) => self.block(b),
            Stmt::If(cond, then, otherwise) => {
                let c = self.condition(cond)?;
                let c = self.src(&c)?;
                self.emit_full(op::IF, false, true, &[c]);
                self.scoped(then)?;
                if let Some(o) = otherwise {
                    self.emit(op::ELSE, &[]);
                    self.scoped(o)?;
                }
                self.emit(op::ENDIF, &[]);
                Ok(())
            }
            Stmt::For(init, cond, step, body) => {
                self.scopes.push(HashMap::new());
                if let Some(i) = init {
                    self.stmt(i)?;
                }
                self.emit(op::LOOP, &[]);
                self.flow.push(Flow::Loop { step: step.clone(), cond_at_end: None });
                if let Some(c) = cond {
                    let c = self.condition(c)?;
                    let c = self.src(&c)?;
                    self.emit_full(op::BREAKC, false, false, &[c]);
                }
                self.scoped(body)?;
                if let Some(st) = step {
                    self.expr(st)?;
                }
                self.flow.pop();
                self.emit(op::ENDLOOP, &[]);
                self.after_loop()?;
                self.scopes.pop();
                Ok(())
            }
            Stmt::While(cond, body) => {
                self.emit(op::LOOP, &[]);
                self.flow.push(Flow::Loop { step: None, cond_at_end: None });
                let c = self.condition(cond)?;
                let c = self.src(&c)?;
                self.emit_full(op::BREAKC, false, false, &[c]);
                self.scoped(body)?;
                self.flow.pop();
                self.emit(op::ENDLOOP, &[]);
                self.after_loop()
            }
            Stmt::DoWhile(body, cond) => {
                self.emit(op::LOOP, &[]);
                self.flow.push(Flow::Loop { step: None, cond_at_end: Some(cond.clone()) });
                self.scoped(body)?;
                let c = self.condition(cond)?;
                let c = self.src(&c)?;
                self.emit_full(op::BREAKC, false, false, &[c]);
                self.flow.pop();
                self.emit(op::ENDLOOP, &[]);
                self.after_loop()
            }
            Stmt::Switch(value, cases) => {
                let v = self.expr(value)?;
                if v.ty.comps() != 1 {
                    return err("switch needs a scalar");
                }
                let v = self.convert(&v, B::Int)?;
                let v = self.src(&v)?;
                self.emit(op::SWITCH, &[v]);
                self.flow.push(Flow::Switch);
                for (labels, body) in cases {
                    for l in labels {
                        match l {
                            Some(e) => {
                                let n = self.const_int(e)?;
                                let o = self.src(&Val::int(n as i32))?;
                                self.emit(op::CASE, &[o]);
                            }
                            None => {
                                self.emit(op::DEFAULT, &[]);
                            }
                        }
                    }
                    self.block(body)?;
                }
                self.flow.pop();
                self.emit(op::ENDSWITCH, &[]);
                self.after_loop()
            }
            Stmt::Break => {
                if self.flow.len() <= self.frames.last().map_or(0, |f| f.flow_depth + usize::from(f.returned.is_some())) {
                    return err("break outside a loop or switch");
                }
                self.emit(op::BREAK, &[]);
                Ok(())
            }
            Stmt::Continue => {
                let Some(Flow::Loop { step, cond_at_end }) =
                    self.flow.iter().rev().find(|f| matches!(f, Flow::Loop { .. })).cloned()
                else {
                    return err("continue outside a loop");
                };
                if let Some(st) = step {
                    self.expr(&st)?;
                }
                if let Some(c) = cond_at_end {
                    let c = self.condition(&c)?;
                    let c = self.src(&c)?;
                    self.emit_full(op::BREAKC, false, false, &[c]);
                }
                self.emit(op::CONTINUE, &[]);
                Ok(())
            }
            Stmt::Discard => {
                let o = self.src(&Val::uint(TRUE))?;
                self.emit_full(op::DISCARD, false, true, &[o]);
                Ok(())
            }
            Stmt::Return(value) => {
                let frame = self.frames.last().cloned().ok_or("return outside a function")?;
                if let (Some(e), Some(ret)) = (value, &frame.ret) {
                    let v = self.expr_for(e, &ret.ty)?;
                    let v = self.coerce(&v, &ret.ty)?;
                    self.store(ret, &v)?;
                } else if let Some(e) = value {
                    self.expr(e)?;
                }
                if let Some(flag) = &frame.returned {
                    self.store(flag, &Val::uint(TRUE))?;
                    self.emit(op::BREAK, &[]);
                }
                Ok(())
            }
        }
    }

    /// After a loop or switch inside a function with early returns: a
    /// return inside it leaves the enclosing flow too.
    fn after_loop(&mut self) -> R<()> {
        if let Some(frame) = self.frames.last().cloned() {
            if let Some(flag) = frame.returned {
                if self.flow.len() > frame.flow_depth {
                    let c = self.src(&flag)?;
                    self.emit_full(op::BREAKC, false, true, &[c]);
                }
            }
        }
        Ok(())
    }

    fn scoped(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Block(b) => self.block(b),
            other => {
                self.scopes.push(HashMap::new());
                let r = self.stmt(other);
                self.scopes.pop();
                r
            }
        }
    }

    /// A condition: a bool scalar.
    fn condition(&mut self, e: &Expr) -> R<Val> {
        let v = self.expr(e)?;
        if v.ty.comps() != 1 {
            if v.ty.comps() > 1 {
                let x = self.component(&v, 0)?;
                return self.convert(&x, B::Bool);
            }
            return err("a condition must be a scalar");
        }
        self.convert(&v, B::Bool)
    }

    fn local(&mut self, d: &VarDecl) -> R<()> {
        let base = self.resolve(&d.ty)?;
        let mut ty = self.with_arrays(base, &d.arrays)?;
        // `float a[] = {...}`: its size from the list.
        if let (Ty::Array(e, 0), Some(Expr::List(items))) = (&ty, &d.init) {
            let per = e.scalar_count().max(1);
            let total: u32 = items.len() as u32;
            let n = if items.iter().all(|i| matches!(i, Expr::List(_))) { total } else { total / per.min(total.max(1)) };
            ty = Ty::Array(e.clone(), n.max(1));
        }
        if ty.is_object() {
            // A local texture or sampler: an alias.
            let v = match &d.init {
                Some(e) => self.expr(e)?,
                None => return err("a local object needs a value"),
            };
            self.declare(&d.name, v);
            return Ok(());
        }
        if d.modifiers.is_const && d.modifiers.is_static || d.modifiers.is_const {
            if let Some(e) = &d.init {
                if ty.is_vector_like() {
                    let v = self.expr_for(e, &ty)?;
                    let v = self.coerce(&v, &ty)?;
                    if v.as_imm().is_some() {
                        self.declare(&d.name, v);
                        return Ok(());
                    }
                    let place = self.tmp(&ty);
                    self.store(&place, &v)?;
                    self.declare(&d.name, place);
                    return Ok(());
                }
            }
        }
        let place = if matches!(ty, Ty::Struct(_)) && holds_array(&ty) && self.indexed_at_run_time(&d.name) {
            // A struct whose array is indexed by a value known when the
            // program runs: all of it in an indexable temporary, so the
            // index is a relative one (x0[r0.x + 4]), not a test of each
            // element.
            let x = self.indexable.len() as u32;
            self.indexable.push(ty.regs().max(1));
            self.from_mem(&ty, Mem { file: file::INDEXABLE_TEMP, slot: x, byte: 0, rel: None, packed: false, row_major: true })
        } else {
            self.tmp(&ty)
        };
        if let Some(e) = &d.init {
            let v = self.expr_for(e, &ty)?;
            let v = self.coerce(&v, &ty)?;
            self.store(&place, &v)?;
        } else if d.modifiers.is_static {
            let zero = self.coerce(&Val::uint(0), &ty.with_base(B::Uint))?;
            self.store(&place, &zero.retyped(ty.clone()))?;
        }
        self.declare(&d.name, place);
        Ok(())
    }

    /// An expression whose type is known from where it goes (an
    /// initializer list takes it).
    pub fn expr_for(&mut self, e: &Expr, ty: &Ty) -> R<Val> {
        if let Expr::List(items) = e {
            let mut comps = Vec::new();
            for item in items {
                let v = match (item, ty) {
                    (Expr::List(_), Ty::Array(inner, _)) => self.expr_for(item, inner)?,
                    (Expr::List(_), Ty::Struct(_)) => {
                        // Nested lists in structs: flattened.
                        self.flat_list(item)?
                    }
                    _ => self.expr(item)?,
                };
                comps.extend(self.scalars(&v)?);
            }
            if comps.len() == 1 && ty.scalar_count() > 1 {
                let c = comps[0].clone();
                comps = vec![c; ty.scalar_count() as usize];
            }
            return self.from_scalars(ty, &comps);
        }
        self.expr(e)
    }

    fn flat_list(&mut self, e: &Expr) -> R<Val> {
        let Expr::List(items) = e else { return self.expr(e) };
        let mut comps = Vec::new();
        for item in items {
            let v = self.flat_list(item)?;
            comps.extend(self.scalars(&v)?);
        }
        let n = comps.len() as u32;
        let b = comps.first().and_then(|c| c.ty.base()).unwrap_or(B::Float);
        let ty = Ty::Array(Box::new(Ty::Scalar(b)), n);
        self.from_scalars(&ty, &comps)
    }
}

/// How far a value of `from` is from a parameter of `to` (None: no
/// implicit conversion).
fn conversion_cost(from: &Ty, to: &Ty) -> Option<u32> {
    if from == to {
        return Some(0);
    }
    match (from, to) {
        (Ty::Scalar(a) | Ty::Vector(a, _), Ty::Scalar(b) | Ty::Vector(b, _)) => {
            let (n, m) = (from.comps(), to.comps());
            let base = u32::from(a != b);
            if n == m {
                Some(base)
            } else if n == 1 {
                Some(2 + base)
            } else if n > m {
                Some(4 + base)
            } else {
                None
            }
        }
        (Ty::Matrix(a, r, c), Ty::Matrix(b, r2, c2)) if r == r2 && c == c2 => Some(u32::from(a != b)),
        (Ty::Array(a, n), Ty::Array(b, m)) if n == m => conversion_cost(a, b),
        (Ty::Texture(_), Ty::Texture(_)) | (Ty::Sampler(_), Ty::Sampler(_)) => Some(0),
        (Ty::Struct(a), Ty::Struct(b)) if a.name == b.name => Some(0),
        (Ty::Scalar(_), Ty::Matrix(..)) => Some(6),
        _ => None,
    }
}

/// Whether a value cannot change while a function runs (so a parameter
/// can be it).
fn is_readonly(v: &Val) -> bool {
    match &v.at {
        At::Reg(r) => matches!(r.file, file::CONSTANT_BUFFER | file::INPUT | file::IMMEDIATE32),
        At::Imm(_) | At::Object(_) => true,
        At::Parts(p) | At::Columns(p) | At::Gather(p) => p.iter().all(is_readonly),
        At::Lazy(m) => m.file == file::CONSTANT_BUFFER,
        _ => false,
    }
}

/// Whether statements return before their end (a return that is not the
/// last statement at the top).
fn has_early_return(body: &[Stmt]) -> bool {
    fn any_return(s: &Stmt) -> bool {
        match s {
            Stmt::Return(_) => true,
            Stmt::Block(b) => b.iter().any(any_return),
            Stmt::If(_, a, b) => any_return(a) || b.as_deref().is_some_and(any_return),
            Stmt::For(_, _, _, b) | Stmt::While(_, b) | Stmt::DoWhile(b, _) => any_return(b),
            Stmt::Switch(_, cases) => cases.iter().any(|(_, b)| b.iter().any(any_return)),
            _ => false,
        }
    }
    let n = body.len();
    body.iter().enumerate().any(|(i, s)| if i + 1 == n && matches!(s, Stmt::Return(_)) { false } else { any_return(s) })
}

/// Whether a type holds an array (a struct's field, at any depth).
fn holds_array(ty: &Ty) -> bool {
    match ty {
        Ty::Array(..) => true,
        Ty::Struct(s) => s.fields.iter().any(|f| holds_array(&f.ty)),
        _ => false,
    }
}

/// Whether an expression, or one inside it, is `f`'s.
fn any_expr(e: &Expr, f: &dyn Fn(&Expr) -> bool) -> bool {
    if f(e) {
        return true;
    }
    match e {
        Expr::Unary(_, x) | Expr::Post(_, x) | Expr::Cast(_, x) | Expr::Field(x, _) => any_expr(x, f),
        Expr::Binary(_, a, b) | Expr::Assign(_, a, b) | Expr::Index(a, b) | Expr::Comma(a, b) => any_expr(a, f) || any_expr(b, f),
        Expr::Ternary(a, b, c) => any_expr(a, f) || any_expr(b, f) || any_expr(c, f),
        Expr::Call(_, args) | Expr::Construct(_, args) | Expr::List(args) => args.iter().any(|a| any_expr(a, f)),
        Expr::Method(o, _, args) => any_expr(o, f) || args.iter().any(|a| any_expr(a, f)),
        _ => false,
    }
}

/// Whether a statement holds an expression that is `f`'s.
fn any_in_stmt(s: &Stmt, f: &dyn Fn(&Expr) -> bool) -> bool {
    let e = |x: &Expr| any_expr(x, f);
    match s {
        Stmt::Expr(x) => e(x),
        Stmt::Decl(d) => d.iter().any(|v| v.init.as_ref().is_some_and(e)),
        Stmt::Block(b) => b.iter().any(|s| any_in_stmt(s, f)),
        Stmt::If(c, a, b) => e(c) || any_in_stmt(a, f) || b.as_deref().is_some_and(|b| any_in_stmt(b, f)),
        Stmt::For(i, c, st, b) => {
            i.as_deref().is_some_and(|i| any_in_stmt(i, f)) || c.as_ref().is_some_and(e) || st.as_ref().is_some_and(e) || any_in_stmt(b, f)
        }
        Stmt::While(c, b) | Stmt::DoWhile(b, c) => e(c) || any_in_stmt(b, f),
        Stmt::Switch(v, cases) => e(v) || cases.iter().any(|(_, b)| b.iter().any(|s| any_in_stmt(s, f))),
        Stmt::Return(Some(x)) => e(x),
        _ => false,
    }
}

impl Gen {
    /// Whether the function being generated indexes an array inside the
    /// local `name` (`name.field[i]`) by something other than a number.
    fn indexed_at_run_time(&self, name: &str) -> bool {
        fn root(e: &Expr) -> Option<&str> {
            match e {
                Expr::Name(n) => Some(n),
                Expr::Field(b, _) | Expr::Index(b, _) => root(b),
                _ => None,
            }
        }
        let Some(f) = self.inlining.last() else { return false };
        let hit = |e: &Expr| match e {
            Expr::Index(base, index) => !matches!(**base, Expr::Name(_)) && root(base) == Some(name) && !matches!(**index, Expr::Int(..)),
            _ => false,
        };
        f.body.as_deref().unwrap_or_default().iter().any(|s| any_in_stmt(s, &hit))
    }
}

/// Whether statements assign to (or pass as out) the name.
fn assigns(body: &[Stmt], name: &str) -> bool {
    fn root(e: &Expr) -> Option<&str> {
        match e {
            Expr::Name(n) => Some(n),
            Expr::Field(b, _) | Expr::Index(b, _) => root(b),
            _ => None,
        }
    }
    fn in_expr(e: &Expr, name: &str) -> bool {
        match e {
            Expr::Assign(_, l, r) => root(l) == Some(name) || in_expr(l, name) || in_expr(r, name),
            Expr::Unary(op, x) if *op == "++" || *op == "--" => root(x) == Some(name) || in_expr(x, name),
            Expr::Post(_, x) => root(x) == Some(name) || in_expr(x, name),
            Expr::Unary(_, x) | Expr::Cast(_, x) | Expr::Field(x, _) => in_expr(x, name),
            Expr::Binary(_, a, b) | Expr::Index(a, b) | Expr::Comma(a, b) => in_expr(a, name) || in_expr(b, name),
            Expr::Ternary(a, b, c) => in_expr(a, name) || in_expr(b, name) || in_expr(c, name),
            // A call may take it as out: counted as a write.
            Expr::Call(_, args) | Expr::Construct(_, args) | Expr::List(args) => {
                args.iter().any(|a| root(a) == Some(name) || in_expr(a, name))
            }
            Expr::Method(o, _, args) => in_expr(o, name) || args.iter().any(|a| root(a) == Some(name) || in_expr(a, name)),
            _ => false,
        }
    }
    fn in_stmt(s: &Stmt, name: &str) -> bool {
        match s {
            Stmt::Expr(e) => in_expr(e, name),
            Stmt::Decl(d) => d.iter().any(|v| v.init.as_ref().is_some_and(|e| in_expr(e, name))),
            Stmt::Block(b) => b.iter().any(|s| in_stmt(s, name)),
            Stmt::If(c, a, b) => in_expr(c, name) || in_stmt(a, name) || b.as_deref().is_some_and(|b| in_stmt(b, name)),
            Stmt::For(i, c, st, b) => {
                i.as_deref().is_some_and(|i| in_stmt(i, name))
                    || c.as_ref().is_some_and(|c| in_expr(c, name))
                    || st.as_ref().is_some_and(|s| in_expr(s, name))
                    || in_stmt(b, name)
            }
            Stmt::While(c, b) | Stmt::DoWhile(b, c) => in_expr(c, name) || in_stmt(b, name),
            Stmt::Switch(v, cases) => in_expr(v, name) || cases.iter().any(|(_, b)| b.iter().any(|s| in_stmt(s, name))),
            Stmt::Return(Some(e)) => in_expr(e, name),
            _ => false,
        }
    }
    body.iter().any(|s| in_stmt(s, name))
}
