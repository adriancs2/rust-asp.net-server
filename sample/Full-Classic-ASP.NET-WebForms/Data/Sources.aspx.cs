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
    public partial class SourcesPage : BasePage
    {
        protected void btnInsert_Click(object sender, EventArgs e)
        {
            sqlCustomers.Insert();
        }

        protected void sqlCustomers_Inserted(object sender, SqlDataSourceStatusEventArgs e)
        {
            lblSql.Text = "Rows inserted: " + e.AffectedRows;
        }

        protected void odsByCategory_Selected(object sender, ObjectDataSourceStatusEventArgs e)
        {
            Log("Selected {0} products", ((List<Product>)e.ReturnValue).Count);
        }
    }
}
