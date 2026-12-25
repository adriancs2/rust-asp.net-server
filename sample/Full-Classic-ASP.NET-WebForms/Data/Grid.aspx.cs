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
    public partial class GridPage : BasePage
    {
        private decimal total;

        protected void Page_Load(object sender, EventArgs e)
        {
            if (!IsPostBack)
            {
                BindAuto();
                gvEmpty.DataSource = new List<Product>();
                gvEmpty.DataBind();
            }
        }

        private void BindAuto()
        {
            gvAuto.DataSource = SampleData.EmployeeTable();
            gvAuto.DataBind();
        }

        protected void gvAuto_PageIndexChanging(object sender, GridViewPageEventArgs e)
        {
            gvAuto.PageIndex = e.NewPageIndex;
            BindAuto();
        }

        protected void gvProducts_RowDataBound(object sender, GridViewRowEventArgs e)
        {
            if (e.Row.RowType == DataControlRowType.DataRow)
            {
                Product product = (Product)e.Row.DataItem;
                total += product.Price * product.Stock;
                if (product.Stock < 10)
                    e.Row.Cells[4].ForeColor = Color.Firebrick;
            }
            else if (e.Row.RowType == DataControlRowType.Footer)
            {
                ((Label)e.Row.FindControl("lblTotal")).Text = "Page value " + total.ToString("C");
            }
        }

        protected void gvProducts_RowCommand(object sender, GridViewCommandEventArgs e)
        {
            Log("RowCommand: {0} ({1})", e.CommandName, e.CommandArgument);
            if (e.CommandName == "Restock")
            {
                int index = Convert.ToInt32(e.CommandArgument);
                int id = (int)gvProducts.DataKeys[index].Value;
                SampleData.Products.Find(p => p.Id == id).Stock += 100;
                gvProducts.DataBind();
                lblGrid.Text = "Restocked product " + id;
            }
        }

        protected void gvProducts_SelectedIndexChanged(object sender, EventArgs e)
        {
            GridViewRow row = gvProducts.SelectedRow;
            lblGrid.Text = "Selected key " + gvProducts.SelectedValue + ", name " + ((Label)row.FindControl("lblName")).Text + ", category " + row.Cells[2].Text;
        }

        protected void gvProducts_RowUpdating(object sender, GridViewUpdateEventArgs e)
        {
            Log("RowUpdating: key {0}, name {1} to {2}", e.Keys["Id"], e.OldValues["Name"], e.NewValues["Name"]);
        }

        protected void gvProducts_RowUpdated(object sender, GridViewUpdatedEventArgs e)
        {
            lblGrid.Text = "Update finished, error: " + (e.Exception != null);
        }

        protected void gvProducts_RowDeleted(object sender, GridViewDeletedEventArgs e)
        {
            lblGrid.Text = "Deleted key " + e.Keys[0];
        }

        protected void gvProducts_Sorting(object sender, GridViewSortEventArgs e)
        {
            Log("Sorting: {0} {1}", e.SortExpression, e.SortDirection);
        }

        protected void gvProducts_PageIndexChanging(object sender, GridViewPageEventArgs e)
        {
            Log("PageIndexChanging: {0}", e.NewPageIndex);
        }
    }
}
