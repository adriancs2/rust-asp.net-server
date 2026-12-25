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
    public partial class CalendarDemoPage : BasePage
    {
        protected void Page_Init(object sender, EventArgs e)
        {
            // A fixed date keeps the page identical on every run.
            calMain.TodaysDate = new DateTime(2025, 3, 12);
            calCustom.TodaysDate = new DateTime(2025, 2, 10);
        }

        protected void calMain_SelectionChanged(object sender, EventArgs e)
        {
            SelectedDatesCollection dates = calMain.SelectedDates;
            lblDates.Text = dates.Count == 1
                ? "Selected " + calMain.SelectedDate.ToString("dddd, d MMMM yyyy")
                : "Selected " + dates.Count + " days from " + dates[0].ToShortDateString() + " to " + dates[dates.Count - 1].ToShortDateString();
        }

        protected void calMain_VisibleMonthChanged(object sender, MonthChangedEventArgs e)
        {
            Log("Month changed from {0:yyyy-MM} to {1:yyyy-MM}", e.PreviousDate, e.NewDate);
        }

        protected void calCustom_DayRender(object sender, DayRenderEventArgs e)
        {
            if (e.Day.IsOtherMonth)
            {
                e.Cell.Text = "";
            }
            else if (e.Day.Date == new DateTime(2025, 2, 14))
            {
                e.Cell.Controls.Add(new LiteralControl("<br />Review"));
                e.Cell.BackColor = Color.LightYellow;
            }
            else if (e.Day.IsWeekend)
            {
                e.Day.IsSelectable = false;
                e.Cell.ForeColor = Color.Gray;
            }
        }
    }
}
