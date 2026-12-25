using System;
using System.Web.UI;

namespace ClassASPNET
{
    public partial class CounterControl : UserControl
    {
        public event EventHandler ValueChanged;

        public string Caption { get; set; }
        public int Step { get; set; } = 1;

        public int Value
        {
            get { return (int)(ViewState["Value"] ?? 0); }
            set { ViewState["Value"] = value; }
        }

        protected void Page_Load(object sender, EventArgs e)
        {
            litCaption.Text = Caption;
        }

        protected void btnUp_Click(object sender, EventArgs e)
        {
            Value += Step;
            ValueChanged?.Invoke(this, EventArgs.Empty);
        }

        protected override void OnPreRender(EventArgs e)
        {
            base.OnPreRender(e);
            lblValue.Text = Value.ToString();
        }
    }
}
