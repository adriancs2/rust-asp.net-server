# Exports the public surface of the Web Forms assemblies (names, types, default values) to src/webforms/types.txt.
# The Rust runtime embeds that file. It needs .NET Framework only when this file is regenerated.
# Lines: T name|base|interfaces|flags   P name|type|default|flags   E event|delegate   C ctor parameter names   M method|parameter count   V enum member|value
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Web, System.Web.Extensions, System.Web.ApplicationServices, System.Data, System.Xml.Linq, System.Drawing, System.Configuration
Add-Type -ReferencedAssemblies System.Web, System.Web.Extensions, System.Drawing, System.Data, System.Configuration, System.Xml, System.Web.ApplicationServices, System.Core -TypeDefinition @'
using System; using System.Collections.Generic; using System.ComponentModel; using System.Globalization; using System.IO; using System.Linq; using System.Reflection; using System.Text; using System.Web.UI;
public static class TypeExport {
    static string N(Type t) {
        if (t == null) return "";
        if (t.IsGenericType && !t.IsGenericTypeDefinition) return N(t.GetGenericTypeDefinition()) + "<" + string.Join(",", t.GetGenericArguments().Select(N)) + ">";
        return (t.FullName ?? t.Name);
    }
    static string Clean(string s) { return s.Replace("\\", "\\\\").Replace("|", "\\p").Replace("\r", "").Replace("\n", "\\n"); }
    static string Def(object v) {
        if (v == null) return "";
        Type t = v.GetType();
        if (v is string) return "s:" + Clean((string)v);
        if (v is bool) return (bool)v ? "b:1" : "b:0";
        if (t.IsEnum) return "i:" + Convert.ToInt64(v).ToString(CultureInfo.InvariantCulture);
        if (v is int || v is short || v is byte) return "i:" + Convert.ToInt32(v).ToString(CultureInfo.InvariantCulture);
        if (v is System.Web.UI.WebControls.Unit) return "s:" + v;
        if (v is System.Web.UI.WebControls.FontUnit) return "s:" + v;
        if (v is System.Drawing.Color) return "s:" + System.Drawing.ColorTranslator.ToHtml((System.Drawing.Color)v);
        return "";
    }
    public static int Run(string path) {
        var web = typeof(Page).Assembly; var ext = typeof(ScriptManager).Assembly; var app = typeof(System.Web.Security.MembershipProvider).Assembly;
        var list = new List<Type>();
        foreach (var a in new[] { web, ext, app }) foreach (var t in a.GetExportedTypes())
            if (t.Namespace != null && (t.Namespace.StartsWith("System.Web.UI") || t.Namespace == "System.Web" || t.Namespace == "System.Web.Security" || t.Namespace == "System.Web.SessionState" || t.Namespace == "System.Web.Caching") && !t.Namespace.Contains("Adapters") && !t.Namespace.Contains("DataVisualization")) list.Add(t);
        foreach (var a in new[] { typeof(object).Assembly, typeof(Uri).Assembly, typeof(System.Data.DataSet).Assembly, typeof(System.Configuration.ConfigurationManager).Assembly, typeof(System.Xml.XmlNode).Assembly })
            foreach (var t in a.GetExportedTypes()) if (typeof(Exception).IsAssignableFrom(t) || (t.IsEnum && (t.Namespace == "System" || t.Namespace == "System.Data" || t.Namespace == "System.ComponentModel"))) list.Add(t);
        var sb = new StringBuilder(); int props = 0;
        BindingFlags own = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static | BindingFlags.DeclaredOnly;
        foreach (var t in list.Distinct().OrderBy(x => x.FullName, StringComparer.Ordinal)) {
            var pc = (ParseChildrenAttribute)Attribute.GetCustomAttribute(t, typeof(ParseChildrenAttribute));
            string flags = (t.IsAbstract ? "a" : "") + (t.IsEnum ? "e" : "") + (t.IsInterface ? "i" : "") + (t.IsValueType && !t.IsEnum ? "v" : "") + (typeof(Exception).IsAssignableFrom(t) ? "x" : "");
            if (pc != null && pc.ChildrenAsProperties) flags += "p" + (string.IsNullOrEmpty(pc.DefaultProperty) ? "" : "=" + pc.DefaultProperty);
            var faces = t.GetInterfaces().Where(i => i.IsPublic && (t.BaseType == null || !t.BaseType.GetInterfaces().Contains(i))).Select(N);
            sb.Append("T " + N(t) + "|" + N(t.BaseType) + "|" + string.Join(";", faces) + "|" + flags + "\n");
            if (t.IsEnum) { foreach (var f in t.GetFields(BindingFlags.Public | BindingFlags.Static)) sb.Append("V " + f.Name + "|" + Convert.ToInt64(f.GetRawConstantValue()) + "\n"); continue; }
            if (typeof(Exception).IsAssignableFrom(t)) continue;
            object inst = null, binst = null;
            if (!t.IsAbstract && !t.ContainsGenericParameters && t.GetConstructor(Type.EmptyTypes) != null && t.Namespace.StartsWith("System.Web.UI")) { try { inst = Activator.CreateInstance(t); } catch { } }
            if (t.BaseType != null && !t.BaseType.IsAbstract && t.BaseType.GetConstructor(Type.EmptyTypes) != null) { try { binst = Activator.CreateInstance(t.BaseType); } catch { } }
            foreach (var p in t.GetProperties(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static)) {
                var g = p.GetGetMethod(true) ?? p.GetSetMethod(true);
                if (g == null || !(g.IsPublic || g.IsFamily || g.IsFamilyOrAssembly) || p.GetIndexParameters().Length > 0) continue;
                bool declared = p.DeclaringType == t; string def = "";
                if (inst != null) {
                    try { def = Def(p.GetValue(inst, null)); } catch { }
                    if (!declared && binst != null) { string bd = ""; try { bd = Def(p.GetValue(binst, null)); } catch { } if (bd == def) continue; }
                    else if (!declared && binst == null) { var dv = (DefaultValueAttribute)Attribute.GetCustomAttribute(p, typeof(DefaultValueAttribute)); if (def == "" || def == "s:" || def == "b:0" || def == "i:0" || (dv != null && Def(dv.Value) == def)) continue; }
                } else if (!declared) continue;
                if (def == "") { var dv = (DefaultValueAttribute)Attribute.GetCustomAttribute(p, typeof(DefaultValueAttribute)); if (dv != null) def = Def(dv.Value); }
                var pm = (PersistenceModeAttribute)Attribute.GetCustomAttribute(p, typeof(PersistenceModeAttribute));
                string fl = (p.GetSetMethod() != null ? "w" : "") + (g.IsStatic ? "s" : "") + (g.IsPublic ? "" : "n");
                if (pm != null && pm.Mode == PersistenceMode.InnerProperty) fl += "I"; if (pm != null && (pm.Mode == PersistenceMode.InnerDefaultProperty || pm.Mode == PersistenceMode.EncodedInnerDefaultProperty)) fl += "D";
                var ti = (TemplateInstanceAttribute)Attribute.GetCustomAttribute(p, typeof(TemplateInstanceAttribute)); if (ti != null && ti.Instances == TemplateInstance.Single) fl += "1";
                sb.Append("P " + p.Name + "|" + N(p.PropertyType) + "|" + def + "|" + fl + "\n"); props++;
            }
            foreach (var ev in t.GetEvents(own)) if (ev.GetAddMethod() != null) sb.Append("E " + ev.Name + "|" + N(ev.EventHandlerType) + "\n");
            foreach (var c in t.GetConstructors().Where(c => c.GetParameters().Length > 0)) sb.Append("C " + string.Join(",", c.GetParameters().Select(p => p.Name + ":" + N(p.ParameterType))) + "\n");
            foreach (var m in t.GetMethods(own).Where(m => !m.IsSpecialName && (m.IsPublic || m.IsFamily || m.IsFamilyOrAssembly)).Select(m => m.Name + "|" + m.GetParameters().Length + (m.ReturnType == typeof(void) ? "" : "|" + N(m.ReturnType))).Distinct()) sb.Append("M " + m + "\n");
        }
        File.WriteAllText(path, sb.ToString(), new UTF8Encoding(false));
        Console.WriteLine(list.Count + " types, " + props + " properties, " + sb.Length + " bytes");
        return 0;
    }
}
'@
$out = Join-Path $PSScriptRoot '..\src\webforms\types.txt'
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
[void][TypeExport]::Run([IO.Path]::GetFullPath($out))
