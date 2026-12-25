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
    public partial class PanelsPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            Log("In async postback: {0}", smMain.IsInAsyncPostBack);
        }

        private void Increase()
        {
            int value = int.Parse(lblInside.Text) + 1;
            lblInside.Text = value.ToString();
            lblOutside.Text = value.ToString();
        }

        protected void btnInside_Click(object sender, EventArgs e)
        {
            Increase();
            ScriptManager.RegisterStartupScript(this, GetType(), "note", "window.lastUpdate = 'inside';", true);
        }

        protected void btnFull_Click(object sender, EventArgs e)
        {
            Increase();
        }

        protected void tmrTick_Tick(object sender, EventArgs e)
        {
            lblTick.Text = "Ticked.";
            upTimer.Update();
        }
    }
}
