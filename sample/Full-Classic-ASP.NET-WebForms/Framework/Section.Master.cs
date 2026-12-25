using System.Web.UI;

namespace ClassASPNET
{
    public partial class SectionMaster : MasterPage
    {
        public string SectionTitle
        {
            get { return lblSection.Text; }
            set { lblSection.Text = value; }
        }
    }
}
