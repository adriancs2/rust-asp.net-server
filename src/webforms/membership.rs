//! System.Web.Security.SqlMembershipProvider over the aspnet_* stored procedures, and the forms-authentication
//! ticket with its identity and principal.
use base64::Engine as _;
use super::services::{self, setting};
use super::tree::R;
use super::{state, types};
use crate::datetime::{now_utc_ticks, to_local, TICKS_PER_SEC};
use crate::obj;
use crate::sqlclient_shim::{run_procedure, Row};
use crate::value::Value;
use crate::vm::{throw, Vm};

pub const SQL: &str = "System.Web.Security.SqlMembershipProvider";
const TICKET: &str = "System.Web.Security.FormsAuthenticationTicket";
const FORMS: &str = "system.web/authentication/forms";

// ---- Provider ----

pub fn create(vm: &mut Vm, name: &str, cfg: &Value) -> R<Value> {
    let get = |k: &str| obj::nv_get(cfg, k);
    let p = Value::managed(SQL);
    p.set("Name", Value::str(name));
    p.set("Description", Value::str(get("description").unwrap_or_default()));
    p.set("ApplicationName", Value::str(get("applicationName").unwrap_or_else(|| "/".into())));
    for (k, key, default) in [("EnablePasswordRetrieval", "enablePasswordRetrieval", false), ("EnablePasswordReset", "enablePasswordReset", true), ("RequiresQuestionAndAnswer", "requiresQuestionAndAnswer", true), ("RequiresUniqueEmail", "requiresUniqueEmail", true)] {
        p.set(k, Value::Bool(get(key).map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(default)));
    }
    for (k, key, default) in [("MinRequiredPasswordLength", "minRequiredPasswordLength", 7), ("MinRequiredNonAlphanumericCharacters", "minRequiredNonalphanumericCharacters", 1), ("MaxInvalidPasswordAttempts", "maxInvalidPasswordAttempts", 5), ("PasswordAttemptWindow", "passwordAttemptWindow", 10)] {
        p.set(k, Value::I4(get(key).and_then(|v| v.parse().ok()).unwrap_or(default)));
    }
    p.set("PasswordStrengthRegularExpression", Value::str(get("passwordStrengthRegularExpression").unwrap_or_default()));
    let format = get("passwordFormat").unwrap_or_else(|| "Hashed".into());
    p.set("PasswordFormat", Value::I4(match format.to_ascii_lowercase().as_str() { "clear" => 0, "encrypted" => 2, _ => 1 }));
    let Some((cs, _)) = services::connection(vm, &get("connectionStringName").unwrap_or_default()) else {
        return throw("System.Configuration.Provider.ProviderException", "The connection name was not found in the applications configuration or the connection string is empty.");
    };
    p.setf("$$cs", Value::str(cs));
    let alg = setting(vm, "system.web/membership", "hashAlgorithmType").filter(|a| !a.is_empty())
        .or_else(|| setting(vm, "system.web/machineKey", "validation").map(|v| if v.eq_ignore_ascii_case("AES") || v.eq_ignore_ascii_case("3DES") { "SHA1".into() } else { v }))
        .unwrap_or_else(|| "HMACSHA256".into());
    p.setf("$$alg", Value::str(alg));
    Ok(p)
}

fn encode(p: &Value, pass: &str, format: i32, salt: &str) -> R<String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    match format {
        0 => Ok(pass.to_string()),
        1 => {
            let salt = b64.decode(salt).unwrap_or_default();
            let text: Vec<u8> = pass.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            let alg = p.f("$$alg").to_display_string().to_ascii_uppercase();
            let out = if let Some(inner) = alg.strip_prefix("HMAC") {
                // The salt is stretched or cut to the length of the default key.
                let key: Vec<u8> = salt.iter().copied().cycle().take(if salt.is_empty() { 0 } else if matches!(inner, "SHA384" | "SHA512") { 128 } else { 64 }).collect();
                crate::crypto::hmac(inner, &key, &text)
            } else {
                crate::crypto::hash(&alg, &[salt, text].concat())
            };
            out.map(|o| b64.encode(o)).ok_or_else(|| format!("Unimplemented external method: {}::EncodePassword({})", SQL, alg))
        }
        _ => super::unimplemented(SQL, "EncryptPassword"),
    }
}

fn now() -> Value { Value::date_k(now_utc_ticks(), 1) }
fn text(v: &str) -> Value { if v.is_empty() { Value::Null } else { Value::str(v) } }

struct Call { rows: Vec<Row>, code: i32, out: Value }

fn call(p: &Value, name: &str, mut params: Vec<(&str, Value)>, out: Option<&str>) -> R<Call> {
    params.insert(0, ("@ApplicationName", p.get("ApplicationName")));
    raw_call(p, name, params, out)
}

fn raw_call(p: &Value, name: &str, params: Vec<(&str, Value)>, out: Option<&str>) -> R<Call> {
    let (rows, code, out) = run_procedure(&p.f("$$cs").to_display_string(), &format!("dbo.{}", name), &params, out)?;
    Ok(Call { rows, code, out })
}

/// Checks a password and keeps the failure counters. `Some(salt, format)` when it is right.
fn check(p: &Value, user: &str, pass: &str, touch: bool, need_approval: bool) -> R<Option<(String, i32)>> {
    let c = call(p, "aspnet_Membership_GetPasswordWithFormat", vec![("@UserName", Value::str(user)), ("@UpdateLastLoginActivityDate", Value::Bool(touch)), ("@CurrentTimeUtc", now())], None)?;
    let Some(r) = c.rows.first() else { return Ok(None) };
    let (format, salt, approved) = (r[1].as_i32(), r[2].to_display_string(), r[5].as_bool());
    if !approved && need_approval { return Ok(None); }
    let same = |a: &str, b: &str| a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0;
    let ok = same(&encode(p, pass, format, &salt)?, &r[0].to_display_string());
    if !ok || r[3].as_i32() != 0 || r[4].as_i32() != 0 {
        let when = |v: &Value| if ok { now() } else { v.clone() };
        call(p, "aspnet_Membership_UpdateUserInfo", vec![
            ("@UserName", Value::str(user)), ("@IsPasswordCorrect", Value::Bool(ok)), ("@UpdateLastLoginActivityDate", Value::Bool(touch)),
            ("@MaxInvalidPasswordAttempts", p.get("MaxInvalidPasswordAttempts")), ("@PasswordAttemptWindow", p.get("PasswordAttemptWindow")), ("@CurrentTimeUtc", now()),
            ("@LastLoginDate", when(&r[6])), ("@LastActivityDate", when(&r[7])),
        ], None)?;
    }
    Ok(ok.then_some((salt, format)))
}

/// Email, question, comment, approved, created, login, activity, password change, key or name, locked, lockout.
fn user(p: &Value, name: &str, key: &Value, r: &[Value]) -> Value {
    let local = |v: &Value| Value::date_k(to_local(v.ticks().unwrap_or(0)), 2);
    let u = Value::managed("System.Web.Security.MembershipUser");
    for (k, v) in [
        ("ProviderName", p.get("Name")), ("UserName", Value::str(name)), ("ProviderUserKey", key.clone()), ("Email", r[0].clone()), ("PasswordQuestion", r[1].clone()), ("Comment", r[2].clone()),
        ("IsApproved", r[3].clone()), ("CreationDate", local(&r[4])), ("LastLoginDate", local(&r[5])), ("LastActivityDate", local(&r[6])), ("LastPasswordChangedDate", local(&r[7])),
        ("IsLockedOut", r[9].clone()), ("LastLockoutDate", local(&r[10])),
    ] { u.set(k, v); }
    u
}

fn check_new_password(vm: &mut Vm, p: &Value, pass: &str) -> bool {
    let symbols = pass.chars().filter(|c| !c.is_alphanumeric()).count() as i32;
    let re = p.gs("PasswordStrengthRegularExpression");
    (pass.chars().count() as i32) >= p.gi("MinRequiredPasswordLength") && symbols >= p.gi("MinRequiredNonAlphanumericCharacters") && pass.chars().count() <= 128
        && (re.is_empty() || vm.external("System.Text.RegularExpressions.Regex", "IsMatch", vec![Value::str(pass), Value::str(re)], None).ok().flatten().map(|v| v.as_bool()).unwrap_or(false))
}

fn new_salt() -> String { base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 16]>()) }

pub fn generate_password(len: usize, symbols: usize) -> String {
    const LETTERS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    const SYMBOLS: &[u8] = b"!@#$%^*()_-+=[{]};:|./?";
    let pick = |set: &[u8]| set[rand::random::<u32>() as usize % set.len()];
    let mut out: Vec<u8> = (0..len).map(|i| if i < symbols { pick(SYMBOLS) } else { pick(LETTERS) }).collect();
    for i in (1..out.len()).rev() { out.swap(i, rand::random::<u32>() as usize % (i + 1)); }
    String::from_utf8(out).unwrap()
}

/// Status codes of the procedures as messages of ProviderException.
fn status(code: i32) -> R<()> {
    let m = match code {
        0 => return Ok(()),
        1 => "The user was not found.", 2 => "The password supplied is wrong.", 3 => "The password-answer supplied is wrong.", 4 => "The password supplied is invalid.  Passwords must conform to the password strength requirements configured for the default provider.",
        5 => "The password-question supplied is invalid.", 6 => "The password-answer supplied is invalid.", 7 => "The E-mail supplied is invalid.", 99 => "The user account has been locked out.", _ => "The Provider encountered an unknown error.",
    };
    throw(if (2..=6).contains(&code) || code == 99 { "System.Web.Security.MembershipPasswordException" } else { "System.Configuration.Provider.ProviderException" }, m)
}

fn list(p: &Value, c: Call) -> Value {
    let coll = Value::managed("System.Web.Security.MembershipUserCollection");
    coll.setf("$items", Value::list(c.rows.iter().map(|r| {
        // These procedures put the name first and the key at position 9.
        let mut x = r[1..].to_vec();
        x[8] = Value::Null;
        user(p, &r[0].to_display_string(), &r[9], &x)
    }).collect()));
    coll
}

pub fn dispatch(vm: &mut Vm, name: &str, a: &[Value]) -> Option<R<Value>> {
    let p = a.first()?.clone();
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    if let Some(prop) = name.strip_prefix("get_") { return Some(Ok(p.get(prop))); }
    Some((|| Ok(match name {
        "set_ApplicationName" => { p.set("ApplicationName", a[1].clone()); Value::Null }
        "ValidateUser" => Value::Bool(!s(1).trim().is_empty() && !s(2).is_empty() && check(&p, s(1).trim(), &s(2), true, true)?.is_some()),
        "GetUser" => {
            let touch = Value::Bool(a.get(2).map(|v| v.as_bool()).unwrap_or(false));
            let by_key = matches!(&a[1], Value::Str(t) if crate::netfx::guid_text(t).is_some() && t.len() >= 32);
            if by_key {
                let c = raw_call(&p, "aspnet_Membership_GetUserByUserId", vec![("@UserId", a[1].clone()), ("@CurrentTimeUtc", now()), ("@UpdateLastActivity", touch.clone())], None)?;
                if let Some(r) = c.rows.first() { return Ok(user(&p, &r[8].to_display_string(), &a[1], r)); }
            }
            if s(1).is_empty() { return Ok(Value::Null); }
            let c = call(&p, "aspnet_Membership_GetUserByName", vec![("@UserName", Value::str(s(1).trim())), ("@CurrentTimeUtc", now()), ("@UpdateLastActivity", touch)], None)?;
            match c.rows.first() { Some(r) => user(&p, s(1).trim(), &r[8], r), None => Value::Null }
        }
        // (user, password, email, question, answer, approved, key, out status)
        "CreateUser" => {
            let (name, pass, mail) = (s(1).trim().to_string(), s(2), s(3).trim().to_string());
            let done = |vm: &mut Vm, code: i32| -> R<()> { if let Some(o @ Value::Ref(_)) = a.last() { vm.write_ref(o, Value::I4(code))?; } Ok(()) };
            let need_answer = p.gb("RequiresQuestionAndAnswer");
            let bad = if name.is_empty() || name.contains(',') || name.chars().count() > 256 { 1 } else if !check_new_password(vm, &p, &pass) { 2 } else if need_answer && s(4).is_empty() { 3 } else if need_answer && s(5).is_empty() { 4 } else if p.gb("RequiresUniqueEmail") && mail.is_empty() { 5 } else { 0 };
            if bad != 0 { done(vm, bad)?; return Ok(Value::Null); }
            let (salt, format) = (new_salt(), p.gi("PasswordFormat"));
            let answer = if s(5).is_empty() { Value::Null } else { Value::str(encode(&p, &s(5).trim().to_lowercase(), format, &salt)?) };
            // Whole seconds, as the provider stores them
            let t = now_utc_ticks() / TICKS_PER_SEC * TICKS_PER_SEC;
            let c = call(&p, "aspnet_Membership_CreateUser", vec![
                ("@UserName", Value::str(name.as_str())), ("@Password", Value::str(encode(&p, &pass, format, &salt)?)), ("@PasswordSalt", Value::str(salt.as_str())), ("@Email", text(&mail)),
                ("@PasswordQuestion", text(&s(4))), ("@PasswordAnswer", answer), ("@IsApproved", Value::Bool(a.get(6).map(|v| v.as_bool()).unwrap_or(true))),
                ("@UniqueEmail", Value::I4(p.gb("RequiresUniqueEmail") as i32)), ("@PasswordFormat", Value::I4(format)), ("@CurrentTimeUtc", Value::date_k(t, 1)),
            ], Some("@UserId"))?;
            let code = if (0..=11).contains(&c.code) { c.code } else { 11 };
            done(vm, code)?;
            if code != 0 { return Ok(Value::Null); }
            let d = Value::date_k(t, 1);
            let zero = Value::date_k(552_877_920_000_000_000, 1); // 1754-01-01
            user(&p, &name, &c.out, &[text(&mail), text(&s(4)), Value::Null, a.get(6).cloned().unwrap_or(Value::Bool(true)), d.clone(), d.clone(), d.clone(), d, Value::Null, Value::Bool(false), zero])
        }
        "UpdateUser" => {
            let u = &a[1];
            let utc = |k: &str| Value::date_k(u.get(k).utc_ticks().unwrap_or(0), 1);
            let c = call(&p, "aspnet_Membership_UpdateUser", vec![
                ("@UserName", u.get("UserName")), ("@Email", u.get("Email")), ("@Comment", u.get("Comment")), ("@IsApproved", Value::Bool(u.gb("IsApproved"))),
                ("@LastLoginDate", utc("LastLoginDate")), ("@LastActivityDate", utc("LastActivityDate")), ("@UniqueEmail", Value::I4(p.gb("RequiresUniqueEmail") as i32)), ("@CurrentTimeUtc", now()),
            ], None)?;
            status(c.code)?;
            Value::Null
        }
        "ChangePassword" => {
            let Some((salt, format)) = check(&p, s(1).trim(), &s(2), false, false)? else { return Ok(Value::Bool(false)) };
            if (s(3).chars().count() as i32) < p.gi("MinRequiredPasswordLength") { return throw("System.ArgumentException", format!("The length of parameter 'newPassword' needs to be greater or equal to '{}'.\r\nParameter name: newPassword", p.gi("MinRequiredPasswordLength"))); }
            if !check_new_password(vm, &p, &s(3)) { return throw("System.ArgumentException", "The parameter 'newPassword' does not match the regular expression specified in config file.\r\nParameter name: newPassword"); }
            let c = call(&p, "aspnet_Membership_SetPassword", vec![("@UserName", Value::str(s(1).trim())), ("@NewPassword", Value::str(encode(&p, &s(3), format, &salt)?)), ("@PasswordSalt", Value::str(salt)), ("@PasswordFormat", Value::I4(format)), ("@CurrentTimeUtc", now())], None)?;
            status(c.code)?;
            Value::Bool(true)
        }
        "ResetPassword" => {
            if !p.gb("EnablePasswordReset") { return throw("System.NotSupportedException", "This provider is not configured to allow password resets. To enable password reset, set enablePasswordReset to \"true\" in the configuration file."); }
            let name = s(1).trim().to_string();
            let c = call(&p, "aspnet_Membership_GetPasswordWithFormat", vec![("@UserName", Value::str(name.as_str())), ("@UpdateLastLoginActivityDate", Value::Bool(false)), ("@CurrentTimeUtc", now())], None)?;
            let Some(r) = c.rows.first() else { status(if c.code == 0 { 1 } else { c.code })?; return Ok(Value::Null) };
            let (format, salt) = (r[1].as_i32(), r[2].to_display_string());
            let pass = generate_password(p.gi("MinRequiredPasswordLength").max(14) as usize, p.gi("MinRequiredNonAlphanumericCharacters").max(0) as usize);
            let answer = if s(2).is_empty() { Value::Null } else { Value::str(encode(&p, &s(2).trim().to_lowercase(), format, &salt)?) };
            let mut params = vec![
                ("@UserName", Value::str(name)), ("@NewPassword", Value::str(encode(&p, &pass, format, &salt)?)), ("@MaxInvalidPasswordAttempts", p.get("MaxInvalidPasswordAttempts")), ("@PasswordAttemptWindow", p.get("PasswordAttemptWindow")),
                ("@PasswordSalt", Value::str(salt)), ("@PasswordFormat", Value::I4(format)), ("@CurrentTimeUtc", now()),
            ];
            if p.gb("RequiresQuestionAndAnswer") { params.push(("@PasswordAnswer", answer)); }
            status(call(&p, "aspnet_Membership_ResetPassword", params, None)?.code)?;
            Value::str(pass)
        }
        "ChangePasswordQuestionAndAnswer" => {
            let Some((salt, format)) = check(&p, s(1).trim(), &s(2), false, false)? else { return Ok(Value::Bool(false)) };
            let answer = if s(4).is_empty() { Value::Null } else { Value::str(encode(&p, &s(4).trim().to_lowercase(), format, &salt)?) };
            status(call(&p, "aspnet_Membership_ChangePasswordQuestionAndAnswer", vec![("@UserName", Value::str(s(1).trim())), ("@NewPasswordQuestion", text(&s(3))), ("@NewPasswordAnswer", answer)], None)?.code)?;
            Value::Bool(true)
        }
        "UnlockUser" => Value::Bool(call(&p, "aspnet_Membership_UnlockUser", vec![("@UserName", Value::str(s(1).trim()))], None)?.code == 0),
        "DeleteUser" => {
            let tables = if a.get(2).map(|v| v.as_bool()).unwrap_or(true) { 15 } else { 1 };
            let c = call(&p, "aspnet_Users_DeleteUser", vec![("@UserName", Value::str(s(1).trim())), ("@TablesToDeleteFrom", Value::I4(tables))], Some("@NumTablesDeletedFrom"))?;
            Value::Bool(c.out.as_i32() > 0)
        }
        "GetUserNameByEmail" => call(&p, "aspnet_Membership_GetUserByEmail", vec![("@Email", text(&s(1)))], None)?.rows.first().map(|r| r[0].clone()).unwrap_or(Value::Null),
        "GetNumberOfUsersOnline" => Value::I4(call(&p, "aspnet_Membership_GetNumberOfUsersOnline", vec![("@MinutesSinceLastInActive", Value::I4(setting(vm, "system.web/membership", "userIsOnlineTimeWindow").and_then(|t| t.parse().ok()).unwrap_or(15))), ("@CurrentTimeUtc", now())], None)?.code),
        "GetAllUsers" | "FindUsersByName" | "FindUsersByEmail" => {
            let find = (name != "GetAllUsers") as usize;
            let mut params = vec![("@PageIndex", a[1 + find].clone()), ("@PageSize", a[2 + find].clone())];
            if find == 1 { params.push((if name.ends_with("Email") { "@EmailToMatch" } else { "@UserNameToMatch" }, a[1].clone())); }
            let c = call(&p, &format!("aspnet_Membership_{}", name), params, None)?;
            if let Some(o @ Value::Ref(_)) = a.last() { vm.write_ref(o, Value::I4(c.code))?; }
            list(&p, c)
        }
        "GetPassword" => return throw("System.NotSupportedException", "This Membership Provider has not been configured to support password retrieval."),
        "Initialize" | "OnValidatingPassword" | "add_ValidatingPassword" | "remove_ValidatingPassword" => Value::Null,
        _ => return super::unimplemented(SQL, name),
    }))())
}

// ---- Tickets ----

fn cookie_name(vm: &mut Vm) -> String { setting(vm, FORMS, "name").unwrap_or(".ASPXAUTH".into()) }
fn minutes(vm: &mut Vm) -> i64 { setting(vm, FORMS, "timeout").and_then(|t| t.parse().ok()).unwrap_or(30) }

fn new_ticket(version: i32, name: &str, issued: Value, expires: Value, persistent: bool, data: &str, path: &str) -> Value {
    let t = Value::managed(TICKET);
    for (k, v) in [("Version", Value::I4(version)), ("Name", Value::str(name)), ("IssueDate", issued), ("Expiration", expires), ("IsPersistent", Value::Bool(persistent)), ("UserData", Value::str(data)), ("CookiePath", Value::str(path))] { t.set(k, v); }
    t
}

fn seal(t: &Value) -> String {
    let utc = |k: &str| Value::I8(t.get(k).utc_ticks().unwrap_or(0));
    let body = Value::list(vec![Value::str("ticket"), t.get("Name"), utc("Expiration"), utc("IssueDate"), t.get("IsPersistent"), t.get("UserData"), t.get("Version"), t.get("CookiePath")]);
    state::seal(&body).replace('+', "-").replace('/', "_")
}

/// FormsAuthentication.Decrypt, also for an expired ticket.
pub fn unseal(text: &str) -> Option<Value> {
    let p = state::open(&text.replace('-', "+").replace('_', "/"))?.items();
    if p.len() < 8 || p[0].to_display_string() != "ticket" { return None; }
    let local = |v: &Value| Value::date_k(to_local(v.as_i64()), 2);
    Some(new_ticket(p[6].as_i32(), &p[1].to_display_string(), local(&p[3]), local(&p[2]), p[4].as_bool(), &p[5].to_display_string(), &p[7].to_display_string()))
}

pub fn expired(t: &Value) -> bool { t.get("Expiration").utc_ticks().unwrap_or(0) < now_utc_ticks() }

fn ticket_for(vm: &mut Vm, user: &str, persistent: bool) -> Value {
    let now = now_utc_ticks();
    let local = |t: i64| Value::date_k(to_local(t), 2);
    let end = now + minutes(vm) * 60 * TICKS_PER_SEC;
    new_ticket(2, user, local(now), local(end), persistent, "", "/")
}

/// Puts the ticket into Response.Cookies: an application may read it back from there right after SetAuthCookie.
fn send(vm: &mut Vm, t: &Value) {
    let (name, expires) = (cookie_name(vm), t.gb("IsPersistent").then(|| t.get("Expiration").utc_ticks()).flatten());
    crate::netfx::set_cookie(vm, name, seal(t), 1, expires);
}

pub fn sign_in(vm: &mut Vm, user: &str, persistent: bool) {
    let t = ticket_for(vm, user, persistent);
    send(vm, &t);
}

/// What the FormsAuthentication module does for every request: the user, and a new cookie after half of the time.
pub fn authenticate(vm: &mut Vm) {
    vm.web.principal = Value::Null;
    vm.web.user = None;
    let name = cookie_name(vm);
    let Some(t) = rusthttp::Request::cookie(&name).and_then(|c| unseal(&c)).filter(|t| !expired(t)) else { return };
    vm.web.user = Some(t.gs("Name"));
    let (issued, end, now) = (t.get("IssueDate").utc_ticks().unwrap_or(0), t.get("Expiration").utc_ticks().unwrap_or(0), now_utc_ticks());
    let sliding = !setting(vm, FORMS, "slidingExpiration").map(|v| v.eq_ignore_ascii_case("false")).unwrap_or(false);
    if sliding && now - issued > end - now {
        let local = |t: i64| Value::date_k(to_local(t), 2);
        let fresh = new_ticket(t.gi("Version"), &t.gs("Name"), local(now), local(now + (end - issued)), t.gb("IsPersistent"), &t.gs("UserData"), "/");
        send(vm, &fresh);
    }
    let id = Value::managed("System.Web.Security.FormsIdentity").with("Ticket", t);
    vm.web.principal = Value::managed("System.Security.Principal.GenericPrincipal").with("Identity", id);
}

/// FormsAuthentication, FormsAuthenticationTicket, identities and principals.
pub fn forms(vm: &mut Vm, class: &str, name: &str, a: &[Value]) -> Option<R<Value>> {
    let s = |i: usize| a.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let short = class.rsplit('.').next().unwrap_or("");
    Some(Ok(match (short, name) {
        ("FormsAuthentication", "Encrypt") => Value::str(seal(&a[0])),
        ("FormsAuthentication", "Decrypt") => unseal(&s(0)).unwrap_or(Value::Null),
        ("FormsAuthentication", "get_Timeout") => Value::obj(crate::value::ObjData::TimeSpan(minutes(vm) * 60 * TICKS_PER_SEC)),
        ("FormsAuthentication", "get_SlidingExpiration") => Value::Bool(!setting(vm, FORMS, "slidingExpiration").map(|v| v.eq_ignore_ascii_case("false")).unwrap_or(false)),
        ("FormsAuthentication", "get_IsEnabled") => Value::Bool(true),
        ("FormsAuthentication", "EnableFormsAuthentication" | "Initialize") => Value::Null,
        ("FormsAuthentication", "GetAuthCookie") => {
            let t = ticket_for(vm, &s(0), a[1].as_bool());
            Value::cookie(cookie_name(vm), seal(&t), true, false, 1, a[1].as_bool().then(|| t.get("Expiration").utc_ticks()).flatten())
        }
        // (version, name, issued, expires, persistent, data[, path]) or (name, persistent, minutes)
        ("FormsAuthenticationTicket", ".ctor") => if a.len() == 4 {
            let now = now_utc_ticks();
            let local = |t: i64| Value::date_k(to_local(t), 2);
            new_ticket(2, &s(1), local(now), local(now + a[3].as_i64() * 60 * TICKS_PER_SEC), a[2].as_bool(), "", "/")
        } else { new_ticket(a[1].as_i32(), &s(2), a[3].clone(), a[4].clone(), a[5].as_bool(), &s(6), if a.len() > 7 { a[7].as_str().unwrap_or_default() } else { "/".into() }.as_str()) },
        ("FormsAuthenticationTicket", "get_Expired") => Value::Bool(expired(&a[0])),
        ("FormsAuthenticationTicket", n) if n.starts_with("get_") => a[0].get(&n[4..]),
        ("FormsIdentity", ".ctor") => Value::managed(class).with("Ticket", a[1].clone()),
        ("GenericIdentity", ".ctor") => Value::managed(class).with("Name", a[1].clone()).with("AuthenticationType", a.get(2).cloned().unwrap_or(Value::str(""))),
        ("GenericPrincipal", ".ctor") => Value::managed(class).with("Identity", a[1].clone()).with("Roles", a[2].clone()),
        ("FormsIdentity" | "GenericIdentity" | "IIdentity" | "ClaimsIdentity", _) => {
            let me = &a[0];
            let ticket = me.get("Ticket");
            match name {
                "get_Name" => if !ticket.is_null() { ticket.get("Name") } else if me.has("Name") { me.get("Name") } else { Value::str(vm.web.user.clone().unwrap_or_default()) },
                "get_IsAuthenticated" => Value::Bool(!ticket.is_null() || if me.has("Name") { !me.gs("Name").is_empty() } else { vm.web.user.is_some() }),
                "get_AuthenticationType" => if !ticket.is_null() { Value::str("Forms") } else if me.has("AuthenticationType") { me.get("AuthenticationType") } else { Value::str(if vm.web.user.is_some() { "Forms" } else { "" }) },
                "get_Ticket" => ticket,
                _ => return None,
            }
        }
        ("GenericPrincipal" | "IPrincipal" | "ClaimsPrincipal", _) => match name {
            "get_Identity" => if a[0].has("Identity") { a[0].get("Identity") } else { Value::managed("System.Security.Principal.GenericIdentity") },
            "IsInRole" => { let r = s(1); if a[0].has("Roles") { Value::Bool(a[0].get("Roles").items().iter().any(|x| x.to_display_string().eq_ignore_ascii_case(&r))) } else { return Some(services::in_role(vm, &r).map(Value::Bool)) } }
            _ => return None,
        },
        _ => { let _ = types::get(class); return None }
    }))
}