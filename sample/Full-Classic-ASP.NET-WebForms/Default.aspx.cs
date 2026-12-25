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
    public partial class DefaultPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            List<Product> products = SampleData.Products;
            lblProducts.Text = products.Count.ToString();
            lblValue.Text = products.Sum(p => p.Price * p.Stock).ToString("C0");
            lblLow.Text = products.Count(p => p.Stock < 10).ToString();
            lblEmployees.Text = SampleData.Employees.Count.ToString();

            if (!IsPostBack)
            {
                gvLow.DataSource = products.Where(p => p.Stock < 10).OrderBy(p => p.Stock).ThenBy(p => p.Name).ToList();
                gvLow.DataBind();
                rptTeam.DataSource = SampleData.Employees;
                rptTeam.DataBind();
            }
        }
    }
}
