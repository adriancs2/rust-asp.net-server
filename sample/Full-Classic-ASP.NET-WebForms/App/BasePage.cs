using System;
using System.Collections.Generic;
using System.Web.UI;

namespace ClassASPNET
{
    /// <summary>Base class of every content page. Records server events and shows them in the master page.</summary>
    public abstract class BasePage : Page
    {
        private readonly List<string> log = new List<string>();

        protected void Log(string format, params object[] args)
        {
            log.Add(args.Length == 0 ? format : string.Format(format, args));
        }

        protected override void OnPreRenderComplete(EventArgs e)
        {
            base.OnPreRenderComplete(e);
            MasterPage master = Master;
            while (master != null)
            {
                SiteMaster site = master as SiteMaster;
                if (site != null)
                    site.ShowLog(log);
                master = master.Master;
            }
        }
    }
}
