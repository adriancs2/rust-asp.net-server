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
    public partial class ValidatorsPage : BasePage
    {
        protected void cuvEven_ServerValidate(object source, ServerValidateEventArgs args)
        {
            int number;
            args.IsValid = int.TryParse(args.Value, out number) && number % 2 == 0;
            Log("ServerValidate: {0} is {1}", args.Value, args.IsValid);
        }

        protected void btnValidate_Click(object sender, EventArgs e)
        {
            int failed = 0;
            foreach (IValidator validator in Page.Validators)
            {
                if (!validator.IsValid)
                    failed++;
            }
            lblValid.Text = Page.IsValid ? "The form is valid." : failed + " validators failed.";
        }

        protected void btnSkip_Click(object sender, EventArgs e)
        {
            lblValid.Text = "Validation skipped.";
        }
    }
}
