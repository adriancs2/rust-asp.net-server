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
    public partial class StatePage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            Application.Lock();
            Application["Hits"] = (int)Application["Hits"] + 1;
            Application.UnLock();
            Session["Visits"] = (int)(Session["Visits"] ?? 0) + 1;

            if (!IsPostBack)
            {
                ViewState["Text"] = "kept";
                ViewState["When"] = new DateTime(2025, 1, 2, 3, 4, 5);
                ViewState["Items"] = new List<string> { "a", "b" };
                ViewState["Product"] = SampleData.Products[0].Clone();
                ViewState["Table"] = new Hashtable { { "k", 1.5m } };
            }

            HttpCookie cookie = Request.Cookies["sample"];
            int seen = cookie == null ? 0 : int.Parse(cookie.Value);
            Response.Cookies.Add(new HttpCookie("sample", (seen + 1).ToString()) { HttpOnly = true, Path = "/" });

            string report = Cache["Report"] as string;
            if (report == null)
            {
                report = "created";
                Cache.Insert("Report", report, null, DateTime.UtcNow.AddMinutes(5), System.Web.Caching.Cache.NoSlidingExpiration);
                report += " now";
            }

            Row("ViewState text", ViewState["Text"]);
            Row("ViewState date", ((DateTime)ViewState["When"]).ToString("u"));
            Row("ViewState list", string.Join("|", (List<string>)ViewState["Items"]));
            Row("ViewState object", ((Product)ViewState["Product"]).Name);
            Row("ViewState hashtable", ((Hashtable)ViewState["Table"])["k"]);
            Row("Session greeting", Session["Greeting"]);
            Row("Session visits", Session["Visits"]);
            Row("Application hits", Application["Hits"]);
            Row("Application started", Application["Started"]);
            Row("Cache", report);
            Row("Cookie", seen);
            Row("Query name", Request.QueryString["name"]);
            Row("Query tag", Request.QueryString["tag"]);
            Row("Query keys", Request.QueryString.Count);
            Row("Context item", Context.Items["Trace"]);
        }

        private void Row(string name, object value)
        {
            TableRow row = new TableRow();
            row.Cells.Add(new TableCell { Text = name });
            row.Cells.Add(new TableCell { Text = value == null ? "(null)" : Server.HtmlEncode(value.ToString()) });
            tblState.Rows.Add(row);
        }

        protected void btnPost_Click(object sender, EventArgs e)
        {
            Log("Posted back");
        }

        protected void btnClear_Click(object sender, EventArgs e)
        {
            Session.Clear();
            Log("Session items: {0}", Session.Count);
        }
    }
}
