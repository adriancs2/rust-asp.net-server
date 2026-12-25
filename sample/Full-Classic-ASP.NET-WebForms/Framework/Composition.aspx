<%@ Page Title="Composition" Language="C#" MasterPageFile="~/Framework/Section.Master" AutoEventWireup="true" CodeBehind="Composition.aspx.cs" Inherits="ClassASPNET.CompositionPage" %>
<%@ MasterType VirtualPath="~/Framework/Section.Master" %>
<%@ Register Src="~/Framework/Counter.ascx" TagPrefix="uc" TagName="Counter" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-cubes"></i> User controls</h2>
        <uc:Counter ID="ucFirst" runat="server" Caption="First counter" OnValueChanged="Counter_ValueChanged" />
        <uc:Counter ID="ucSecond" runat="server" Caption="Second counter" Step="5" OnValueChanged="Counter_ValueChanged" />
        <asp:PlaceHolder ID="phLoaded" runat="server" />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-screwdriver-wrench"></i> Custom server controls</h2>
        <p><sample:StatusBadge ID="badge" runat="server" Status="Running <ok>" Level="3" CssClass="tag" ToolTip="Current status" /></p>
        <p><sample:QuantityPicker ID="picker" runat="server" OnQuantityChanged="picker_QuantityChanged" /></p>
        <p><sample:RatingInput ID="rating" runat="server" Value="2" OnChanged="rating_Changed" OnCleared="rating_Cleared" /></p>
        <sample:TitledPanel ID="panel" runat="server" Heading="Template heading"><BodyTemplate><h3><%# Container.Heading %></h3><asp:Label ID="lblInner" runat="server" Text="Content from a template" /></BodyTemplate></sample:TitledPanel>
    </div>
</div>
<div class="card"><asp:Button ID="btnPost" runat="server" Text="Post back" /> <asp:Label ID="lblCompose" runat="server" CssClass="result" Text="Nothing happened yet." /></div>
</asp:Content>
