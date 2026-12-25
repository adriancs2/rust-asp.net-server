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
    public partial class ExpressionsPage : BasePage
    {
        protected int[] Numbers = { 3, 4, 7, 10 };
        protected List<string> Names = new List<string> { "Ann", "Bob & Co" };

        protected void Page_Load(object sender, EventArgs e)
        {
            Page.DataBind();
        }

        protected string Greeting(string name)
        {
            return "Hello, " + name;
        }
    }
}
