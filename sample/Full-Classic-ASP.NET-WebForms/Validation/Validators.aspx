<%@ Page Title="Validators" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Validators.aspx.cs" Inherits="ClassASPNET.ValidatorsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<asp:ValidationSummary ID="vsMain" runat="server" CssClass="summary" HeaderText="Please correct the following:" ValidationGroup="Main" DisplayMode="BulletList" />
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-clipboard-check"></i> Registration</h2>
        <div class="field"><asp:Label ID="lblUser" runat="server" AssociatedControlID="txtUser" Text="User name" /><asp:TextBox ID="txtUser" runat="server" />
            <asp:RequiredFieldValidator ID="rfvUser" runat="server" ControlToValidate="txtUser" ErrorMessage="User name is required." Text="Required" CssClass="error" Display="Dynamic" ValidationGroup="Main" /></div>
        <div class="field"><asp:Label ID="lblMail" runat="server" AssociatedControlID="txtMail" Text="Email" /><asp:TextBox ID="txtMail" runat="server" />
            <asp:RegularExpressionValidator ID="revMail" runat="server" ControlToValidate="txtMail" ValidationExpression="\w+([-+.']\w+)*@\w+([-.]\w+)*\.\w+" ErrorMessage="Enter a valid email address." CssClass="error" ValidationGroup="Main" /></div>
        <div class="field"><asp:Label ID="lblYears" runat="server" AssociatedControlID="txtYears" Text="Age" /><asp:TextBox ID="txtYears" runat="server" />
            <asp:RangeValidator ID="rvYears" runat="server" ControlToValidate="txtYears" MinimumValue="18" MaximumValue="99" Type="Integer" ErrorMessage="Age must be from 18 to 99." CssClass="error" ValidationGroup="Main" /></div>
        <div class="field"><asp:Label ID="lblFrom" runat="server" AssociatedControlID="txtFrom" Text="From date" /><asp:TextBox ID="txtFrom" runat="server" />
            <asp:CompareValidator ID="cvType" runat="server" ControlToValidate="txtFrom" Operator="DataTypeCheck" Type="Date" ErrorMessage="From must be a date." CssClass="error" ValidationGroup="Main" /></div>
        <div class="field"><asp:Label ID="lblTo" runat="server" AssociatedControlID="txtTo" Text="To date" /><asp:TextBox ID="txtTo" runat="server" />
            <asp:CompareValidator ID="cvOrder" runat="server" ControlToValidate="txtTo" ControlToCompare="txtFrom" Operator="GreaterThanEqual" Type="Date" ErrorMessage="To must not be before From." CssClass="error" ValidationGroup="Main" /></div>
        <div class="field"><asp:Label ID="lblEven" runat="server" AssociatedControlID="txtEven" Text="Even number" /><asp:TextBox ID="txtEven" runat="server" />
            <asp:CustomValidator ID="cuvEven" runat="server" ControlToValidate="txtEven" OnServerValidate="cuvEven_ServerValidate" ClientValidationFunction="checkEven" ErrorMessage="The number must be even." CssClass="error" ValidationGroup="Main" /></div>
        <asp:Button ID="btnValidate" runat="server" Text="Validate" ValidationGroup="Main" OnClick="btnValidate_Click" />
        <asp:Button ID="btnSkip" runat="server" Text="Skip validation" CausesValidation="false" OnClick="btnSkip_Click" CssClass="btn-plain" />
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-object-ungroup"></i> Second validation group</h2>
        <asp:DropDownList ID="ddlPick" runat="server"><asp:ListItem>Pick one</asp:ListItem><asp:ListItem>First</asp:ListItem></asp:DropDownList>
        <asp:RequiredFieldValidator ID="rfvPick" runat="server" ControlToValidate="ddlPick" InitialValue="Pick one" ErrorMessage="Pick an option." CssClass="error" ValidationGroup="Second" SetFocusOnError="true" EnableClientScript="false" />
        <asp:Button ID="btnSecond" runat="server" Text="Validate second" ValidationGroup="Second" OnClick="btnValidate_Click" />
        <asp:ValidationSummary ID="vsSecond" runat="server" ValidationGroup="Second" DisplayMode="SingleParagraph" ShowMessageBox="false" EnableClientScript="false" />
    </div>
</div>
<asp:Label ID="lblValid" runat="server" CssClass="result" Text="Not validated." />
<script>
    function checkEven(source, args) { args.IsValid = args.Value % 2 === 0; }
</script>
</asp:Content>
