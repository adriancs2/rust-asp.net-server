using System;
using System.Collections;
using System.Collections.Generic;
using System.Data;
using System.Drawing;
using System.Linq;
using System.Text;
using System.Web;
using System.Web.UI;
using System.Web.UI.HtmlControls;
using System.Web.UI.WebControls;

namespace ClassASPNET
{
    public partial class RuntimePage : BasePage
    {
        private readonly List<KeyValuePair<string, string>> facts = new List<KeyValuePair<string, string>>();

        private void Fact(string name, object value)
        {
            facts.Add(new KeyValuePair<string, string>(name, Convert.ToString(value)));
        }

        private enum Shade { Light = 1, Dark = 2 }

        private struct Point3
        {
            public int X, Y;
            public Point3(int x, int y) { X = x; Y = y; }
            public override string ToString() { return "(" + X + "; " + Y + ")"; }
        }

        private static IEnumerable<int> Squares(int count)
        {
            for (int i = 1; i <= count; i++)
                yield return i * i;
        }

        private static void Swap(ref int a, ref int b)
        {
            int t = a; a = b; b = t;
        }

        protected void Page_Load(object sender, EventArgs e)
        {
            Fact("Request.Path", Request.Path);
            Fact("Request.AppRelativeCurrentExecutionFilePath", Request.AppRelativeCurrentExecutionFilePath);
            Fact("Request.HttpMethod", Request.HttpMethod);
            Fact("ResolveUrl", ResolveUrl("~/Default.aspx"));
            Fact("Server.HtmlEncode", Server.HtmlEncode("<a href=\"x\">'&'</a>"));
            Fact("Server.UrlEncode", Server.UrlEncode("a b&c=d/e"));
            Fact("HttpUtility.UrlDecode", HttpUtility.UrlDecode("a+b%26c"));
            Fact("MapPath", System.IO.File.Exists(Server.MapPath("~/Web.config")));
            Fact("AppSettings", System.Configuration.ConfigurationManager.AppSettings["PageSize"]);

            Fact("Numbers", string.Format(System.Globalization.CultureInfo.InvariantCulture, "{0:N0}|{1:F3}|{2:P1}|{3:000}|{4:X4}|{5:0.##}|{6,6}|{7,-4}|", 1234567, 3.14159, 0.256, 7, 255, 2.5, 42, "ab"));
            Fact("Currency", (-1234.5m).ToString("C") + " " + 10m / 4m + " " + Math.Round(2.345m, 2));
            Fact("Dates", new DateTime(2024, 2, 29, 15, 4, 5).AddYears(1).ToString("f") + " | " + new DateTime(2024, 2, 29).DayOfWeek + " | " + new DateTime(2024, 12, 25).ToString("yyyy-MM-ddTHH:mm:ss"));
            Fact("TimeSpan", (new DateTime(2024, 3, 1) - new DateTime(2024, 2, 1)).TotalDays + " " + TimeSpan.FromMinutes(135));
            Fact("Parse", int.Parse("12") + double.Parse("0.5") + " " + DateTime.Parse("2024-05-06").ToString("d") + " " + bool.Parse("true") + " " + decimal.Parse("9.90"));
            Fact("Strings", "Padding".PadLeft(10, '.') + "|" + "a,b;c".Split(',', ';').Length + "|" + "Hello".IndexOf('l') + "|" + "Hello".Insert(5, "!").Remove(0, 1) + "|" + string.Concat("x", 1, 'c', true) + "|" + "abc".CompareTo("abd"));
            Fact("Chars", char.IsDigit('5') + "|" + char.ToUpper('q') + "|" + (char)('a' + 2) + "|" + (int)'A' + "|" + new string('z', 3));
            Fact("Enum", Shade.Dark + "|" + (int)Shade.Dark + "|" + Enum.Parse(typeof(Shade), "Light") + "|" + string.Join(",", Enum.GetNames(typeof(Shade))) + "|" + Enum.IsDefined(typeof(Shade), 3));

            Point3 first = new Point3(1, 2);
            Point3 copy = first;
            copy.X = 9;
            Fact("Struct copy", first + " " + copy);
            int left = 1, right = 2;
            Swap(ref left, ref right);
            Fact("Ref", left + "," + right);
            int? none = null;
            int? some = 5;
            Fact("Nullable", none.HasValue + "|" + (none ?? 7) + "|" + some.Value + "|" + (some + none).HasValue);
            long big = 5000000000L;
            unchecked { Fact("Integers", big * 2 + "|" + (int)big + "|" + int.MaxValue / 2 + "|" + -7 % 3 + "|" + (7 >> 1) + "|" + (uint)-1 + "|" + (byte)300); }
            Fact("Doubles", 1.0 / 3 + "|" + Math.Sqrt(2) + "|" + Math.Pow(2, 10) + "|" + 0.1 * 3 + "|" + (int)2.9 + "|" + Math.Floor(-1.5) + "|" + 1e20);

            Fact("Iterator", string.Join(" ", Squares(4)));
            Fact("Linq", string.Join(" ", SampleData.Products.GroupBy(p => p.Category).OrderBy(g => g.Key).Select(g => g.Key + "=" + g.Count())));
            Fact("Linq numbers", Squares(5).Where(n => n > 3).Sum() + "|" + Squares(3).Average().ToString("0.00") + "|" + Squares(3).Any(n => n == 4) + "|" + Squares(4).Last() + "|" + Enumerable.Range(1, 3).Aggregate((a, b) => a * b));
            Dictionary<string, int> map = new Dictionary<string, int> { { "one", 1 }, { "two", 2 } };
            int found;
            string pairs = "";
            foreach (KeyValuePair<string, int> pair in map)
                pairs += pair.Key + pair.Value + " ";
            Fact("Dictionary", pairs + map.TryGetValue("two", out found) + found + map.ContainsKey("six"));
            Queue<int> queue = new Queue<int>(new[] { 1, 2 });
            Stack<string> stack = new Stack<string>();
            stack.Push("a"); stack.Push("b");
            Fact("Queue and Stack", queue.Dequeue() + stack.Pop() + stack.Count);
            int[,] matrix = new int[2, 2];
            matrix[1, 0] = 4;
            int[] sorted = { 3, 1, 2 };
            Array.Sort(sorted);
            Fact("Arrays", matrix[1, 0] + matrix[0, 0] + "|" + string.Join("", sorted) + "|" + matrix.Length);

            string caught = "";
            try { object o = "text"; caught += (int)o; }
            catch (InvalidCastException) { caught += "cast "; }
            try { string s = null; caught += s.Length; }
            catch (NullReferenceException) { caught += "null "; }
            try { caught += int.Parse("x"); }
            catch (FormatException) { caught += "format "; }
            try { int zero = left - 2; caught += 1 / zero; }
            catch (DivideByZeroException) { caught += "zero "; }
            try { caught += sorted[5]; }
            catch (IndexOutOfRangeException) { caught += "range "; }
            try { caught += map["missing"]; }
            catch (KeyNotFoundException) { caught += "key "; }
            try { try { throw new ApplicationException("inner"); } finally { caught += "finally "; } }
            catch (Exception ex) { caught += ex.Message + " " + ex.GetType().FullName; }
            Fact("Exceptions", caught);

            Func<int, int> twice = n => n * 2;
            Action<string> append = s => caught = s;
            append("delegate");
            Func<int, int> chain = twice;
            Fact("Delegates", chain(21) + caught);
            var shape = new { Width = 3, Name = "box" };
            Fact("Anonymous type", shape.Width + shape.Name + " " + shape);
            Fact("Regex", System.Text.RegularExpressions.Regex.Replace("a1b22", @"\d+", m => "<" + m.Value + ">") + System.Text.RegularExpressions.Regex.Match("key=val", @"(\w+)=(\w+)").Groups[2].Value);
            Fact("Base64", Convert.ToBase64String(Encoding.UTF8.GetBytes("Rust")) + " " + Encoding.UTF8.GetString(Convert.FromBase64String("QVNQ")));
            using (System.Security.Cryptography.SHA256 sha = System.Security.Cryptography.SHA256.Create())
                Fact("SHA256", BitConverter.ToString(sha.ComputeHash(Encoding.UTF8.GetBytes("abc"))).Replace("-", "").Substring(0, 16).ToLowerInvariant());
            System.Xml.Linq.XElement xml = System.Xml.Linq.XElement.Parse("<r><i n='1'>x</i><i n='2'>y</i></r>");
            Fact("XElement", string.Join(",", xml.Elements("i").Select(x => x.Attribute("n").Value + x.Value)));
            Fact("Json", new System.Web.Script.Serialization.JavaScriptSerializer().Serialize(new { id = 1, names = new[] { "a", "b" }, ok = true }));
            DataTable table = SampleData.EmployeeTable();
            DataView view = new DataView(table) { RowFilter = "Department = 'Sales'", Sort = "FullName DESC" };
            Fact("DataView", view.Count + " " + view[0]["FullName"] + " " + table.Compute("SUM(Id)", "") + " " + table.Select("Rating > 4").Length);

            gvFacts.DataSource = facts;
            gvFacts.DataBind();
            ClientScript.RegisterStartupScript(GetType(), "ready", "window.pageReady = true;", true);
            ClientScript.RegisterClientScriptBlock(GetType(), "block", "var fromServer = 1;", true);
            ClientScript.RegisterHiddenField("hiddenFact", "42");
        }
    }
}
