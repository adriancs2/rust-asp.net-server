using System;
using System.Collections.Generic;
using SampleDependency1;
using SampleDependency2;

namespace ClassASPNET
{
    public partial class DependenciesPage : BasePage
    {
        protected void Page_Load(object sender, EventArgs e)
        {
            if (!IsPostBack)
            {
                RunDemo();
            }
        }

        protected void btnRun_Click(object sender, EventArgs e)
        {
            RunDemo();
        }

        private void RunDemo()
        {
            string customer = string.IsNullOrWhiteSpace(txtCustomer.Text) ? "Alice" : txtCustomer.Text.Trim();
            int qty;
            if (!int.TryParse(txtQty.Text, out qty) || qty < 1) qty = 3;
            int fibN;
            if (!int.TryParse(txtFib.Text, out fibN) || fibN < 0) fibN = 10;

            InvoiceService svc = new InvoiceService();
            string summary = svc.BuildSummary(customer, qty);
            lblSummary.Text = "<strong>Summary:</strong> " + Server.HtmlEncode(summary);

            OrderItem item = new OrderItem
            {
                Name = "Widget",
                UnitPrice = new Money(1250, "USD"),
                Quantity = qty
            };
            Money bonus = new Money(500, "USD");
            Money grandTotal = item.Total().Add(bonus);

            FormatterBase baseFmt = new FormatterBase();
            FormatterBase dep2Fmt = new BracketFormatter();
            FormatterBase dep1Fmt = new CustomFormatter();

            string caughtEx = "none";
            try
            {
                MathHelper.ThrowSample(99);
            }
            catch (DependencyException ex)
            {
                caughtEx = ex.Message + " (Code=" + ex.Code + ")";
            }

            List<KeyValuePair<string, string>> rows = new List<KeyValuePair<string, string>>();
            rows.Add(new KeyValuePair<string, string>("SampleDependency1.InvoiceService.BuildSummary (transitive -> Dep2)", summary));
            rows.Add(new KeyValuePair<string, string>("Static .cctor (InvoiceService.Prefix -> MathHelper.Banner)", InvoiceService.Prefix));
            rows.Add(new KeyValuePair<string, string>("Cross-assembly struct (OrderItem.Total + $5.00 bonus)", grandTotal.Format()));
            rows.Add(new KeyValuePair<string, string>("Virtual dispatch (FormatterBase / BracketFormatter / CustomFormatter)", baseFmt.FormatLabel("A", "1") + " | " + dep2Fmt.FormatLabel("B", "2") + " | " + dep1Fmt.FormatLabel("C", "3")));
            rows.Add(new KeyValuePair<string, string>("Static array initializer (MathHelper.SumWeights)", MathHelper.SumWeights().ToString()));
            rows.Add(new KeyValuePair<string, string>("Pure integer loop (MathHelper.Fibonacci(" + fibN + "))", MathHelper.Fibonacci(fibN).ToString()));
            rows.Add(new KeyValuePair<string, string>("Enum + user string (MathHelper.BuildTag)", MathHelper.BuildTag("LIVE", Severity.Error)));
            rows.Add(new KeyValuePair<string, string>("Cross-assembly delegate (ComputeWithCallback)", MathHelper.ComputeWithCallback(qty, x => x * 10).ToString()));
            rows.Add(new KeyValuePair<string, string>("Internal dependency delegate (DoubleViaInternalDelegate)", MathHelper.DoubleViaInternalDelegate(qty).ToString()));
            rows.Add(new KeyValuePair<string, string>("Typed catch of dependency exception (DependencyException)", caughtEx));

            gvResults.DataSource = rows;
            gvResults.DataBind();
        }
    }
}
