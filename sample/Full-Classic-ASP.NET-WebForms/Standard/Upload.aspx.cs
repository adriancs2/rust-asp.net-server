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
    public partial class UploadPage : BasePage
    {
        protected void btnUpload_Click(object sender, EventArgs e)
        {
            if (!fuFile.HasFile)
            {
                lblInfo.Text = "Choose a file first.";
                return;
            }
            HttpPostedFile file = fuFile.PostedFile;
            string content = Encoding.UTF8.GetString(fuFile.FileBytes);
            lblInfo.Text = string.Format("{0}, {1} bytes, {2}: {3}", HttpUtility.HtmlEncode(fuFile.FileName), file.ContentLength, file.ContentType, HttpUtility.HtmlEncode(content));
            Log("Files in request: {0}", Request.Files.Count);
        }
    }
}
