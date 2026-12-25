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
    public partial class ListingPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            if (!IsPostBack)
            {
                lvTiles.DataSource = SampleData.Employees;
                lvTiles.DataBind();
            }
        }

        protected void lvProducts_ItemCommand(object sender, ListViewCommandEventArgs e)
        {
            Log("ItemCommand: {0}", e.CommandName);
        }

        protected void lvProducts_Sorting(object sender, ListViewSortEventArgs e)
        {
            Log("Sorting: {0} {1}", e.SortExpression, e.SortDirection);
        }

        protected void lvProducts_ItemDataBound(object sender, ListViewItemEventArgs e)
        {
            if (e.Item.ItemType == ListViewItemType.DataItem)
            {
                Product product = (Product)((ListViewDataItem)e.Item).DataItem;
                Label name = e.Item.FindControl("lblName") as Label;
                if (name != null && product.Discontinued)
                    name.Font.Strikeout = true;
            }
        }

        protected void lvProducts_SelectedIndexChanged(object sender, EventArgs e)
        {
            lblList.Text = "Selected key " + lvProducts.SelectedDataKey.Value;
        }

        protected void lvProducts_ItemInserting(object sender, ListViewInsertEventArgs e)
        {
            e.Values["Category"] = "Produce";
        }

        protected void lvProducts_ItemInserted(object sender, ListViewInsertedEventArgs e)
        {
            lblList.Text = "Inserted " + e.Values["Name"];
        }

        protected void lvProducts_ItemUpdated(object sender, ListViewUpdatedEventArgs e)
        {
            lblList.Text = "Updated to " + e.NewValues["Name"];
        }
    }
}
