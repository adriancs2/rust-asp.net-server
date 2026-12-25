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
    public partial class CompositionPage : BasePage
    {
        protected void Page_Init(object sender, EventArgs e)
        {
            CounterControl loaded = (CounterControl)LoadControl("~/Framework/Counter.ascx");
            loaded.ID = "ucLoaded";
            loaded.Caption = "Loaded from code";
            loaded.Step = 10;
            loaded.ValueChanged += Counter_ValueChanged;
            phLoaded.Controls.Add(loaded);
        }

        protected void Page_Load(object sender, EventArgs e)
        {
            Master.SectionTitle = "Nested master, title set by the page";
            if (!IsPostBack)
                panel.DataBind();
        }

        protected void Counter_ValueChanged(object sender, EventArgs e)
        {
            CounterControl counter = (CounterControl)sender;
            lblCompose.Text = counter.Caption + " is now " + counter.Value;
            badge.Status = "Changed";
        }

        protected void picker_QuantityChanged(object sender, EventArgs e)
        {
            lblCompose.Text = "Quantity " + picker.Quantity;
        }

        protected void rating_Changed(object sender, EventArgs e)
        {
            lblCompose.Text = "Rating " + rating.Value;
        }

        protected void rating_Cleared(object sender, EventArgs e)
        {
            lblCompose.Text = "Rating cleared";
        }
    }
}
