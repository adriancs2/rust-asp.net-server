<%@ Page Title="Calendar" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="CalendarDemo.aspx.cs" Inherits="ClassASPNET.CalendarDemoPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-regular fa-calendar"></i> Day, week and month selection</h2>
        <asp:Calendar ID="calMain" runat="server" CssClass="calendar" VisibleDate="2025-03-01" SelectionMode="DayWeekMonth" FirstDayOfWeek="Monday" OnSelectionChanged="calMain_SelectionChanged" OnVisibleMonthChanged="calMain_VisibleMonthChanged">
            <TodayDayStyle CssClass="today" /><SelectedDayStyle CssClass="picked" /><OtherMonthDayStyle CssClass="other" />
            <TitleStyle BackColor="White" Font-Bold="true" /><DayHeaderStyle ForeColor="Gray" />
        </asp:Calendar>
    </div>
    <div class="card">
        <h2><i class="fa-regular fa-calendar-check"></i> Custom day rendering</h2>
        <asp:Calendar ID="calCustom" runat="server" VisibleDate="2025-02-01" SelectedDate="2025-02-14" DayNameFormat="FirstLetter" NextPrevFormat="ShortMonth" TitleFormat="Month" ShowGridLines="true" OnDayRender="calCustom_DayRender" Caption="Holidays" />
    </div>
</div>
<asp:Label ID="lblDates" runat="server" CssClass="result" Text="No date selected." />
</asp:Content>
