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
    public partial class RecordsPage : BasePage
    {
        protected void dvProduct_ItemUpdated(object sender, DetailsViewUpdatedEventArgs e)
        {
            lblRecord.Text = "Updated " + e.Keys["Id"] + " to " + e.NewValues["Name"];
            fvProduct.DataBind();
        }

        protected void dvProduct_ItemInserted(object sender, DetailsViewInsertedEventArgs e)
        {
            lblRecord.Text = "Inserted " + e.Values["Name"];
        }

        protected void dvProduct_ItemDeleted(object sender, DetailsViewDeletedEventArgs e)
        {
            lblRecord.Text = "Deleted " + e.Keys["Id"];
        }

        protected void dvProduct_ModeChanged(object sender, EventArgs e)
        {
            Log("DetailsView mode: {0}", dvProduct.CurrentMode);
        }

        protected void fvProduct_ItemUpdated(object sender, FormViewUpdatedEventArgs e)
        {
            lblRecord.Text = "FormView updated " + e.NewValues["Name"] + ", discontinued " + e.NewValues["Discontinued"];
        }

        protected void fvProduct_ItemCommand(object sender, FormViewCommandEventArgs e)
        {
            Log("FormView command: {0}", e.CommandName);
        }
    }
}
